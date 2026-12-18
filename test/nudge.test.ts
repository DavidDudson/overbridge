import { describe, expect, test } from "bun:test";
import type { AgentState } from "../src/agent-state";
import { DraftHold, draftHoldOf } from "../src/ci-hold";
import { duplicatesOf, decideNudge, failingChecks, needHash, needsOf, nudgeMessage, recordSent, routeMainFix, withoutMainOnly, type NudgeRecord } from "../src/nudge";
import { emptyNudgeReport, nudgeKey, nudgeTick, type NudgeDeps } from "../src/nudge-run";
import { mainRedQuery, parseMainRed, readMainRed } from "../src/main-red";
import { defaultWatchConfig, type WatchConfig } from "../src/project-config";
import type { PrRow } from "../src/pr-rows";
import type { State, WorkspaceState } from "../src/state";
import { duplicateHolders, duplicateLines, type TriageClaim } from "../src/pr-triage";
import { watchMarks, WatchMark } from "../src/watch";

const T0 = Date.parse("2026-12-01T00:00:00.000Z");
const MIN = 60_000;
const SLUG = "acme/app";

const row = (pr: number, over: Partial<PrRow> = {}): PrRow => ({
  repo: SLUG,
  number: pr,
  title: "x",
  url: `https://github.com/${SLUG}/pull/${pr}`,
  author: "me",
  draft: false,
  updatedAt: "2026-12-01T00:00:00Z",
  mergeable: "MERGEABLE",
  mergeState: "CLEAN",
  ci: "success",
  head: `h${pr}`,
  ...over,
});

describe("needs", () => {
  test("names the failed checks, and only the failed ones", () => {
    expect(
      failingChecks([
        { name: "lint", status: "COMPLETED", conclusion: "FAILURE" },
        { name: "test", status: "COMPLETED", conclusion: "SUCCESS" },
        { name: "build", status: "IN_PROGRESS" },
        { context: "ci/legacy", state: "ERROR" },
        { name: "lint", status: "COMPLETED", conclusion: "TIMED_OUT" },
      ]),
    ).toEqual(["ci/legacy", "lint"]);
  });

  test("a clean PR has none; a conflict, red CI, bot threads and behind each are one", () => {
    expect(needsOf(row(1))).toEqual([]);
    const needs = needsOf(row(1, { mergeable: "CONFLICTING", mergeState: "DIRTY", ci: "failure", failing: ["lint"], botThreads: 2 }));
    expect(needs.map((n) => n.kind)).toEqual(["conflict", "ci", "threads"]);
    expect(needs[0]!.text).toContain("/merge-main");
    expect(needs[1]!.text).toContain("lint");
    expect(needs[2]!.text).toContain("2 unresolved bot review threads");
    expect(needsOf(row(1, { mergeState: "BEHIND" })).map((n) => n.kind)).toEqual(["behind"]);
  });

  test("a blocked PR says why: requested changes or threads from people", () => {
    const needs = needsOf(row(1, { mergeState: "BLOCKED", decision: "CHANGES_REQUESTED", humanThreads: 1 }));
    expect(needs).toHaveLength(1);
    expect(needs[0]!.text).toContain("a reviewer requested changes");
    expect(needs[0]!.text).toContain("1 unresolved review thread from people");
    expect(needsOf(row(1, { mergeState: "BLOCKED", decision: "REVIEW_REQUIRED" }))).toEqual([]);
  });

  test("a check also red on the default branch is marked, and alone is no need", () => {
    const main = { branch: "main", failing: ["e2e"] };
    const r = row(1, { ci: "failure", failing: ["e2e", "lint"] });
    expect(needsOf(r, main)[0]!.text).toBe("failing checks: lint; failing checks also red on main: e2e");
    const only = row(1, { ci: "failure", failing: ["e2e"] });
    expect(withoutMainOnly(needsOf(only, main), only, main)).toEqual([]);
    expect(withoutMainOnly(needsOf(r, main), r, main)).toHaveLength(1);
  });

  test("the hash ignores order and the head, and changes with the needs", () => {
    const a = needHash([{ pr: 1, needs: needsOf(row(1, { ci: "failure", failing: ["b", "a"], head: "x" })) }]);
    const same = needHash([{ pr: 1, needs: needsOf(row(1, { ci: "failure", failing: ["b", "a"], head: "y" })) }]);
    const other = needHash([{ pr: 1, needs: needsOf(row(1, { ci: "failure", failing: ["a"] })) }]);
    expect(a).toBe(same);
    expect(a).not.toBe(other);
  });
});

describe("draft hold", () => {
  const HOUR = 60 * MIN;
  const at = (hoursAgo: number) => new Date(T0 - hoursAgo * HOUR).toISOString();

  test("holds a draft whose head commit is at least the hold old, and nothing else", () => {
    expect(draftHoldOf(row(1, { draft: true, headPushedAt: at(24) }), T0, 24)).toBe(DraftHold.Held);
    expect(draftHoldOf(row(1, { draft: true, headPushedAt: at(23) }), T0, 24)).toBe(DraftHold.Open);
    expect(draftHoldOf(row(1, { draft: false, headPushedAt: at(48) }), T0, 24)).toBe(DraftHold.Open);
    expect(draftHoldOf(row(1, { draft: true }), T0, 24)).toBe(DraftHold.Open);
    expect(draftHoldOf(row(1, { draft: true, headPushedAt: at(48) }), T0, 0)).toBe(DraftHold.Open);
  });

  test("a held draft needs no conflict, CI or behind fix, but keeps bot threads and a reviewer's block", () => {
    const r = row(1, { draft: true, mergeable: "CONFLICTING", ci: "failure", failing: ["lint"], botThreads: 1 });
    expect(needsOf(r, undefined, DraftHold.Held).map((n) => n.kind)).toEqual(["threads"]);
    expect(needsOf(row(1, { mergeState: "BEHIND" }), undefined, DraftHold.Held)).toEqual([]);
    expect(needsOf(row(1, { decision: "CHANGES_REQUESTED" }), undefined, DraftHold.Held).map((n) => n.kind)).toEqual(["blocked"]);
  });

  test("nudgeTick leaves a held draft's conflict alone", () => {
    const stale = row(7, { draft: true, mergeable: "CONFLICTING", mergeState: "DIRTY", headPushedAt: at(30) });
    expect(world({ workspaces: { w1: ws("b7", 7) }, rows: [stale] }).tick().nudged).toHaveLength(0);
    expect(world({ workspaces: { w1: ws("b7", 7) }, rows: [{ ...stale, headPushedAt: at(1) }] }).tick().nudged).toHaveLength(1);
  });
});

describe("config", () => {
  test("defaults: on, 30 minute cooldown, flag after 3, no thaw", () => {
    expect(defaultWatchConfig()).toMatchObject({ nudge: true, nudgeCooldownMinutes: 30, nudgeMax: 3, nudgeThaw: false });
  });
});

describe("decideNudge", () => {
  const s = { cooldownMinutes: 30, maxNudges: 3 };
  const at = (min: number) => T0 + min * MIN;
  const rec = (over: Partial<NudgeRecord> = {}): NudgeRecord => ({ hash: "h", at: new Date(T0).toISOString(), count: 1, ...over });

  test("sends the first time, waits out the cooldown, then sends again", () => {
    expect(decideNudge(undefined, "h", T0, s)).toEqual({ act: "send" });
    expect(decideNudge(rec(), "h", at(29), s)).toEqual({ act: "hold", why: "nudged lately" });
    expect(decideNudge(rec(), "h", at(30), s)).toEqual({ act: "send" });
  });

  test("a new need-set waits for the cooldown too, then resets the count", () => {
    expect(decideNudge(rec({ count: 3 }), "new", at(10), s).act).toBe("hold");
    expect(decideNudge(rec({ count: 3 }), "new", at(31), s)).toEqual({ act: "send" });
    expect(recordSent(rec({ count: 3 }), "new", "t").count).toBe(1);
    expect(recordSent(rec({ count: 2 }), "h", "t").count).toBe(3);
  });

  test("the same need-set after max nudges is flagged, not sent", () => {
    expect(decideNudge(rec({ count: 3 }), "h", at(31), s)).toEqual({ act: "flag" });
    expect(decideNudge(rec({ count: 2 }), "h", at(31), s)).toEqual({ act: "send" });
  });

  test("a failed delivery waits the cooldown", () => {
    expect(decideNudge(rec({ at: new Date(T0 - 999 * MIN).toISOString(), failedAt: new Date(T0).toISOString() }), "h", at(5), s).act).toBe("hold");
  });
});

describe("message", () => {
  test("a single PR lists its needs and the standing instructions", () => {
    const m = nudgeMessage([{ pr: 7, url: "https://x/7", needs: needsOf(row(7, { mergeable: "CONFLICTING", ci: "failure", failing: ["lint"] })) }]);
    expect(m).toStartWith("overbridge watch nudge: https://x/7 needs you. (1) merge conflict");
    expect(m).toContain("(2) failing checks: lint");
    expect(m).toContain("also red on the default branch");
    expect(m).toContain("overbridge check");
    expect(m).not.toMatch(/[\n\r]/);
  });

  test("a stack goes bottom to top in one message and skips layers with no need", () => {
    const m = nudgeMessage([
      { pr: 1, url: "https://x/1", needs: [] },
      { pr: 2, url: "https://x/2", needs: needsOf(row(2, { mergeState: "BEHIND" })) },
      { pr: 3, url: "https://x/3", needs: needsOf(row(3, { botThreads: 1 })) },
    ]);

    expect(m).toContain("Your stack has 3 PRs, work bottom to top, and 2 of them need you");
    expect(m.indexOf("[1] https://x/2")).toBeLessThan(m.indexOf("[2] https://x/3"));
    expect(m).not.toContain("https://x/1:");
  });

  test("the main-wide role says who fixes it", () => {
    const needs = needsOf(row(1, { ci: "failure", failing: ["e2e"] }), { branch: "main", failing: ["e2e"] });
    const fixer = nudgeMessage([{ pr: 1, url: "u", needs }], { role: "fixer", checks: ["e2e"], branch: "main" });
    const other = nudgeMessage([{ pr: 1, url: "u", needs }], { role: "other", fixer: "ws9", checks: ["e2e"], branch: "main" });
    expect(fixer).toContain("you are the one workspace routed to fix it");
    expect(other).toContain("ws9 is routed to fix it: do not fix it here");
  });

  test("routing keeps the workspace already routed, else the lowest PR", () => {
    const c = [{ ws: "b", pr: 9 }, { ws: "a", pr: 12 }];
    expect(routeMainFix(c, undefined)).toBe("b");
    expect(routeMainFix(c, "a")).toBe("a");
    expect(routeMainFix(c, "gone")).toBe("b");
    expect(routeMainFix([], undefined)).toBeUndefined();
  });
});

describe("main-wide breakage read", () => {
  test("one query for every repo, and only owner/name slugs", () => {
    const q = mainRedQuery(["acme/app", "evil\"}", "acme/lib"]);
    expect(q).toContain('r0:repository(owner:"acme",name:"app")');
    expect(q).toContain('r1:repository(owner:"acme",name:"lib")');
    expect(q).not.toContain("evil");
  });

  test("reads the failing checks of each default branch", () => {
    const reply = JSON.stringify({
      data: {
        r0: { defaultBranchRef: { name: "main", target: { oid: "x", statusCheckRollup: { contexts: { nodes: [{ __typename: "CheckRun", name: "e2e", status: "COMPLETED", conclusion: "FAILURE" }, { __typename: "CheckRun", name: "lint", status: "COMPLETED", conclusion: "SUCCESS" }] } } } } },
        r1: null,
      },
    });

    const read = parseMainRed(reply, ["acme/app", "acme/lib"]);
    expect(read.get("acme/app")).toEqual({ branch: "main", failing: ["e2e"] });
    expect(read.has("acme/lib")).toBe(false);
  });

  test("a failed read claims nothing is red", () => {
    expect(readMainRed(["acme/app"], () => ({ ok: false, stdout: "", stderr: "boom" })).size).toBe(0);
    expect(readMainRed([], () => { throw new Error("not called"); }).size).toBe(0);
  });
});

/** A world of workspaces, agents and rows; `nudge` records what was sent. */
function world(over: {
  workspaces: Record<string, WorkspaceState>;
  rows: PrRow[];
  agents?: Record<string, AgentState | undefined>;
  state?: Partial<State>;
  config?: Partial<WatchConfig>;
  main?: Record<string, { branch: string; failing: string[] }>;
  stacks?: Record<string, { branch: string; pr?: number }[]>;
  now?: number;
  failSend?: boolean;
}) {
  const state: State = { version: 1, workspaces: over.workspaces, ...over.state };
  const sent: { ws: string; prompt: string }[] = [];
  const thawed: string[] = [];
  const logs: string[] = [];
  const clock = { now: over.now ?? T0 };

  const deps: NudgeDeps = {
    state: () => state,
    agent: (ws) => ({ state: over.agents && ws in over.agents ? over.agents[ws] : "done" }),
    slug: () => SLUG,
    now: () => clock.now,
    update: (fn) => fn(state),
    log: (l) => logs.push(l),
    stackLayers: (_repo, branch) => over.stacks?.[branch],
    mainRed: () => new Map(Object.entries(over.main ?? {})),
    nudge: (ws, prompt) => {
      if (over.failSend) throw new Error("no pane");
      sent.push({ ws, prompt });
    },
    thaw: (ws) => void thawed.push(ws),
  };

  const config: WatchConfig = { ...defaultWatchConfig(), ...over.config };

  const tick = (sentBefore: ReadonlySet<string> = new Set()) => {
    const report = emptyNudgeReport();
    nudgeTick(deps, { rows: over.rows }, config, report, { sent: sentBefore });

    return report;
  };

  return { state, sent, thawed, logs, clock, tick };
}

const ws = (branch: string, pr: number, over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "t", repos: { app: { branch, pr } }, ...over });

const conflicting = row(7, { mergeable: "CONFLICTING", mergeState: "DIRTY" });

describe("nudgeTick", () => {
  test("nudges an idle workspace once, then not within the cooldown", () => {
    const w = world({ workspaces: { w1: ws("b7", 7) }, rows: [conflicting] });
    expect(w.tick().nudged).toHaveLength(1);
    expect(w.sent[0]!.ws).toBe("w1");
    expect(w.sent[0]!.prompt).toContain("merge conflict");
    w.clock.now += 10 * MIN;
    expect(w.tick().nudged).toHaveLength(0);
    w.clock.now += 25 * MIN;
    expect(w.tick().nudged).toHaveLength(1);
    expect(w.state.nudges?.[nudgeKey("w1", SLUG, 7)]?.count).toBe(2);
  });

  test("never nudges a busy, asking or unknown agent", () => {
    for (const state of ["busy", "waiting", undefined] as const) {
      // SAFETY: a partial fixture; the code under test reads only the fields set here
      const w = world({ workspaces: { w1: ws("b7", 7) }, rows: [conflicting], agents: { w1: state } });
      expect(w.tick().nudged).toHaveLength(0);
    }
  });

  test("a workspace a trigger just messaged, or woke within the cooldown, is left alone", () => {
    expect(world({ workspaces: { w1: ws("b7", 7) }, rows: [conflicting] }).tick(new Set(["w1"])).nudged).toHaveLength(0);
    const firedAt = new Date(T0 - 5 * MIN).toISOString();
    const watching = { [`${SLUG}#7`]: { repo: "app", slug: SLUG, branch: "b7", pr: 7, ws: "w1", since: firedAt, noticedAt: firedAt, firedAt } };
    expect(world({ workspaces: { w1: ws("b7", 7) }, rows: [conflicting], state: { watching } }).tick().nudged).toHaveLength(0);
  });

  test("a PR with no needs sends nothing and clears an old record", () => {
    const key = nudgeKey("w1", SLUG, 7);
    const w = world({ workspaces: { w1: ws("b7", 7) }, rows: [row(7)], state: { nudges: { [key]: { hash: "h", at: "t", count: 2 } } } });
    expect(w.tick().nudged).toHaveLength(0);
    expect(w.state.nudges?.[key]).toBeUndefined();
  });

  test("the same needs after max nudges are flagged once, not sent", () => {
    const w = world({ workspaces: { w1: ws("b7", 7) }, rows: [conflicting], config: { nudgeMax: 2 } });

    for (let i = 0; i < 2; i++) {
      expect(w.tick().nudged).toHaveLength(1);
      w.clock.now += 31 * MIN;
    }

    const report = w.tick();
    expect(report.nudged).toHaveLength(0);
    expect(report.stuck).toHaveLength(1);
    expect(w.sent).toHaveLength(2);
    const rec = w.state.nudges?.[nudgeKey("w1", SLUG, 7)];
    expect(rec?.flagged).toBeDefined();
    expect(watchMarks({ ...w.state, watching: { [`${SLUG}#7`]: { repo: "app", slug: SLUG, branch: "b7", pr: 7, ws: "w1", since: "t", noticedAt: "t" } } }, [conflicting]).get(conflicting.url)).toBe(WatchMark.Stuck);
  });

  test("a changed need-set is sent again after the cooldown, with the count reset", () => {
    const w = world({ workspaces: { w1: ws("b7", 7) }, rows: [conflicting], config: { nudgeMax: 1 } });
    w.tick();
    w.clock.now += 31 * MIN;
    const next = world({ workspaces: { w1: ws("b7", 7) }, rows: [row(7, { botThreads: 1 })], state: { nudges: w.state.nudges }, now: w.clock.now, config: { nudgeMax: 1 } });
    expect(next.tick().nudged).toHaveLength(1);
    expect(next.state.nudges?.[nudgeKey("w1", SLUG, 7)]?.count).toBe(1);
  });

  test("a paused or opted-out PR is never nudged", () => {
    const entry = { repo: "app", slug: SLUG, branch: "b7", pr: 7, ws: "w1", since: "t", noticedAt: "t", paused: "t" };
    expect(world({ workspaces: { w1: ws("b7", 7) }, rows: [conflicting], state: { watching: { [`${SLUG}#7`]: entry } } }).tick().nudged).toHaveLength(0);
    expect(world({ workspaces: { w1: ws("b7", 7) }, rows: [conflicting], state: { unwatched: [`${SLUG}#7`] } }).tick().nudged).toHaveLength(0);
  });

  test("an iceboxed workspace is left alone unless nudge-thaw is on, which only thaws it", () => {
    // SAFETY: a partial fixture; the code under test reads only the fields set here
    const iceboxed = ws("b7", 7, { iceboxed: { since: "t", dropped: [] } as WorkspaceState["iceboxed"] });
    const off = world({ workspaces: { w1: iceboxed }, rows: [conflicting] });
    expect(off.tick().nudged).toHaveLength(0);
    expect(off.thawed).toEqual([]);
    const on = world({ workspaces: { w1: iceboxed }, rows: [conflicting], config: { nudgeThaw: true } });
    const report = on.tick();
    expect(report.nudged).toHaveLength(0);
    expect(on.thawed).toEqual(["w1"]);
  });

});

describe("nudgeTick routing", () => {
  test("a review environment, a departing workspace and nudge: false get nothing", () => {
    // SAFETY: a partial fixture; the code under test reads only the fields set here
    expect(world({ workspaces: { w1: ws("b7", 7, { review: {} as WorkspaceState["review"] }) }, rows: [conflicting] }).tick().nudged).toHaveLength(0);
    // SAFETY: a partial fixture; the code under test reads only the fields set here
    expect(world({ workspaces: { w1: ws("b7", 7, { removing: { since: new Date().toISOString() } as WorkspaceState["removing"] }) }, rows: [conflicting] }).tick().nudged).toHaveLength(0);
    expect(world({ workspaces: { w1: ws("b7", 7) }, rows: [conflicting], config: { nudge: false } }).tick().nudged).toHaveLength(0);
  });

  test("a stack gets one message for every layer, bottom to top", () => {
    const stacks = { b1: [{ branch: "b1", pr: 1 }, { branch: "b2", pr: 2 }, { branch: "b3", pr: 3 }] };

    const w = world({
      workspaces: { stack: ws("b3", 3), pr1: ws("b1", 1), pr2: ws("b2", 2) },
      rows: [row(1, { mergeState: "BEHIND" }), row(2), row(3, { mergeable: "CONFLICTING" })],
      stacks: { b1: stacks.b1, b2: stacks.b1, b3: stacks.b1 },
    });

    const report = w.tick();
    expect(w.sent.map((s) => s.ws)).toEqual(["pr1"]);
    expect(report.duplicates.map((d) => d.ws).toSorted()).toEqual(["pr2", "stack"]);
    expect(w.sent[0]!.prompt).toContain("Your stack has 3 PRs");
    expect(w.sent[0]!.prompt.indexOf("pull/1")).toBeLessThan(w.sent[0]!.prompt.indexOf("pull/3"));
  });

  test("a duplicate holder of a stack's layer is reported and never nudged", () => {
    const stack = [{ branch: "b1", pr: 1 }, { branch: "b2", pr: 2 }];

    const w = world({
      workspaces: { owner: ws("b2", 2), single: ws("b1", 1) },
      rows: [row(1, { mergeState: "BEHIND" }), row(2)],
      stacks: { b1: stack, b2: stack },
    });
    // both workspaces resolve to the same stack, so they hold equal PRs: the name breaks the tie

    const report = w.tick();
    expect(report.duplicates).toHaveLength(1);
    expect(w.sent).toHaveLength(1);
  });

  test("a main-wide break: one workspace is routed to fix it, the others are not nudged for it", () => {
    const red = row(0, { ci: "failure", failing: ["e2e"] });

    const w = world({
      workspaces: { a: ws("b10", 10), b: ws("b11", 11), c: ws("b12", 12) },
      rows: [{ ...red, number: 10, url: "u10" }, { ...red, number: 11, url: "u11" }, { ...red, number: 12, url: "u12", failing: ["e2e", "lint"] }],
      main: { [SLUG]: { branch: "main", failing: ["e2e"] } },
    });

    const report = w.tick();
    expect(w.state.mainFix).toEqual({ [SLUG]: "a" });
    expect(report.nudged.map((n) => n.ws).toSorted()).toEqual(["a", "c"]);
    expect(w.sent.find((s) => s.ws === "a")!.prompt).toContain("you are the one workspace routed to fix it");
    const c = w.sent.find((s) => s.ws === "c")!.prompt;
    expect(c).toContain("a is routed to fix it");
    expect(c).toContain("failing checks: lint");
  });

  test("a failed delivery is recorded and retried after the cooldown", () => {
    const w = world({ workspaces: { w1: ws("b7", 7) }, rows: [conflicting], failSend: true });
    expect(w.tick().nudged[0]!.outcome).toStartWith("failed: no pane");
    expect(w.state.nudges?.[nudgeKey("w1", SLUG, 7)]?.failedAt).toBeDefined();
    w.clock.now += 5 * MIN;
    expect(w.tick().nudged).toHaveLength(0);
  });
});

describe("duplicate holders", () => {
  const claim = (ws: string, prs: number[], over: Partial<TriageClaim> = {}): TriageClaim => ({ ws, slug: SLUG, prs: new Set(prs), iceboxed: false, idle: true, ...over });

  test("single-PR workspaces repeat the stack that covers them", () => {
    const d = duplicateHolders([claim("pr-2795", [2795]), claim("pr-2796", [2796]), claim("pr-2799", [2795, 2796, 2799], { idle: false })]);
    expect(d.map((x) => [x.ws, x.of])).toEqual([["pr-2795", "pr-2799"], ["pr-2796", "pr-2799"]]);
    expect(duplicateLines(d)[0]).toContain("idle");
  });

  test("the workspace the watch holds keeps the PR", () => {
    const d = duplicateHolders([claim("pr-2781", [2781]), claim("watch-pioneer-2781", [2781], { watched: true })]);
    expect(d).toMatchObject([{ ws: "pr-2781", of: "watch-pioneer-2781" }]);
  });

  test("an active agent keeps a PR over an idle twin; other repos and partial overlaps are not duplicates", () => {
    expect(duplicatesOf([{ ws: "a", prs: new Set([1]), idle: true, watched: false }, { ws: "b", prs: new Set([1]), idle: false, watched: false }]).get("a")).toBe("b");
    expect(duplicateHolders([claim("a", [1, 2]), claim("b", [2, 3])])).toEqual([]);
    expect(duplicateHolders([claim("a", [1]), claim("b", [1], { slug: "acme/other" })])).toEqual([]);
  });
});
