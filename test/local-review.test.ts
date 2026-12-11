import { describe, expect, test } from "bun:test";
import { AgentKind } from "../src/agent-kind";
import { check, type HookInput } from "../src/guard";
import { expiryDue, localReviewRows, SUMMARY_MAX_CHARS, summaryProblem } from "../src/local-review";
import { createLocalReviewController } from "../src/local-review-pane";
import { localReviewTick, type LocalReviewDeps } from "../src/local-review-tick";
import { renderLocalReview } from "../src/local-review-view";
import { localReviewBadgeOf } from "../src/my-badges";
import { asksToShip, SHIP_ASK_REASON } from "../src/ship-ask";
import { IceboxReason, ReviewStatus, type State, withState, type WorkspaceState, workspaceFault } from "../src/state";

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");
const NOW = Date.parse("2026-12-11T12:00:00Z");
const MINUTE = 60_000;
const IDLE = 30;

const mark = { summary: "adds the local review lane", at: "2026-12-11T11:00:00Z", heads: { app: "a".repeat(40) } };

const workspace = (over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "2026-12-01T00:00:00Z", repos: { app: { branch: "feat/1-x" } }, localReview: mark, ...over });

const stateOf = (workspaces: Record<string, WorkspaceState>): State => ({ version: 1, workspaces });

const resting = { state: "done" as const, atMs: NOW - IDLE * MINUTE };

describe("summaryProblem", () => {
  test("a one-line summary passes", () => {
    expect(summaryProblem("  adds the lane  ")).toBeUndefined();
  });

  test.each([
    [undefined, "--summary"],
    ["   ", "--summary"],
    ["one\ntwo", "one line"],
    ["ok\x1b]0;title\x07", "control characters"],
    ["x".repeat(SUMMARY_MAX_CHARS + 1), `keep it to ${SUMMARY_MAX_CHARS}`],
  ])("refuses %p", (summary, message) => {
    expect(summaryProblem(summary)).toContain(message);
  });
});

describe("expiryDue", () => {
  test("a live mark whose agent rested past the idle time expires", () => {
    expect(expiryDue({ w: workspace(), live: true, agent: resting, focused: false }, NOW, IDLE)).toBe(true);
  });

  test("one minute short of the idle time does not", () => {
    expect(expiryDue({ w: workspace(), live: true, agent: { ...resting, atMs: NOW - (IDLE - 1) * MINUTE }, focused: false }, NOW, IDLE)).toBe(false);
  });

  test.each([
    ["a stale mark", { live: false }],
    ["a focused tab", { focused: true }],
    ["a busy agent", { agent: { state: "busy" as const, atMs: NOW - IDLE * MINUTE } }],
    ["a waiting agent", { agent: { state: "waiting" as const, atMs: NOW - IDLE * MINUTE } }],
    ["an admin workspace", { w: workspace({ admin: { since: "2026-12-01T00:00:00Z" } }) }],
    ["an iceboxed workspace", { w: workspace({ iceboxed: { since: "2026-12-01T00:00:00Z" } }) }],
    ["a review environment", { w: workspace({ review: { slug: "o/r", pr: 1, status: ReviewStatus.Ready, since: "2026-12-01T00:00:00Z" } }) }],
    ["a workspace being removed", { w: workspace({ removing: { since: new Date(NOW).toISOString() } }) }],
  ])("%s stays", (_, over) => {
    expect(expiryDue({ w: workspace(), live: true, agent: resting, focused: false, ...over }, NOW, IDLE)).toBe(false);
  });
});

describe("state", () => {
  test("a local review mark is a valid record, a bad one is a fault", () => {
    expect(workspaceFault(workspace())).toBeUndefined();
    expect(workspaceFault(JSON.parse(JSON.stringify({ ...workspace(), localReview: { summary: 3 } })))).toContain("localReview");
  });
});

describe("localReviewRows", () => {
  test("lists only workspaces iceboxed for local review, newest first", () => {
    const state = stateOf({
      older: workspace({ iceboxed: { since: "2026-12-10T00:00:00Z", reason: IceboxReason.LocalReview } }),
      newer: workspace({ iceboxed: { since: "2026-12-11T00:00:00Z", reason: IceboxReason.LocalReview }, localReview: { ...mark, summary: "newer work" } }),
      frozen: workspace({ iceboxed: { since: "2026-12-11T00:00:00Z", reason: IceboxReason.Frozen } }),
      live: workspace(),
    });

    expect(localReviewRows(state)).toEqual([
      { ws: "newer", summary: "newer work", since: "2026-12-11T00:00:00Z", claims: ["app:feat/1-x"] },
      { ws: "older", summary: mark.summary, since: "2026-12-10T00:00:00Z", claims: ["app:feat/1-x"] },
    ]);
  });
});

function tickDeps(state: State, over: Partial<LocalReviewDeps> = {}) {
  const frozen: string[] = [];
  const logged: string[] = [];
  const reported: string[] = [];

  const deps: LocalReviewDeps = {
    state: () => state,
    live: () => true,
    agent: () => resting,
    focused: () => undefined,
    idleMinutes: () => IDLE,
    freeze: async (ws) => void frozen.push(ws),
    now: () => NOW,
    log: (line) => void logged.push(line),
    report: (ws) => void reported.push(ws),
    ...over,
  };

  return { deps, frozen, logged, reported };
}

describe("localReviewTick", () => {
  test("ices each expired workspace and leaves the rest", async () => {
    const state = stateOf({ due: workspace(), unmarked: workspace({ localReview: undefined }), shown: workspace() });
    const { deps, frozen } = tickDeps(state, { focused: () => "shown" });

    expect(await localReviewTick(deps)).toEqual(["due"]);
    expect(frozen).toEqual(["due"]);
  });

  test("a workspace that cannot be iceboxed is logged and the tick goes on", async () => {
    const state = stateOf({ dirty: workspace(), clean: workspace() });

    const { deps, logged, reported } = tickDeps(state, {
      freeze: async (ws) => {
        if (ws === "dirty") {
          throw new Error("dirty has uncommitted changes in app; commit first");
        }
      },
    });

    expect(await localReviewTick(deps)).toEqual(["clean"]);
    expect(logged.join("\n")).toContain("dirty could not be iceboxed for local review: dirty has uncommitted changes");
    expect(reported).toEqual(["dirty"]);
  });
});

describe("the Local review pane", () => {
  const rows = [{ ws: "w1", summary: "adds the lane", since: "2026-12-11T11:00:00Z", claims: ["app:feat/1-x"] }];

  test("draws each row with its summary and the count in the bottom border", () => {
    const two = [...rows, { ws: "w2", summary: "second", since: "2026-12-11T10:00:00Z", claims: [] }];
    const lines = renderLocalReview(two, { selected: 0, offset: 0, height: 8, width: 70, message: "", now: NOW }).map(strip);
    expect(lines.join("\n")).toContain("Local review");
    expect(lines.join("\n")).toContain("adds the lane");
    expect(lines.at(-1)).toMatch(/[^0-9]2 awaiting/);
  });

  test("a summary with control characters is drawn without them", () => {
    const text = renderLocalReview([{ ...rows[0]!, summary: "ok\x1b]0;x\x07" }], { selected: 0, offset: 0, height: 8, width: 70, message: "", now: NOW }).join("\n");
    expect(text).not.toContain("\x1b]0");
  });

  test("an empty list says how a workspace gets there", () => {
    expect(strip(renderLocalReview([], { selected: 0, offset: 0, height: 8, width: 90, message: "", now: NOW }).join("\n"))).toContain("nothing awaits local review");
  });

  test("enter thaws the selected workspace and d drops it, each in a child", async () => {
    withState((s) => {
      s.workspaces.parked = workspace({ iceboxed: { since: "2026-12-11T11:00:00Z", reason: IceboxReason.LocalReview } });
    });

    try {
      const ran: string[][] = [];
      const controller = createLocalReviewController(async (args) => (ran.push([...args]), ""));
      controller.reload();
      controller.key("enter", () => {});
      await Bun.sleep(0);
      controller.key("d", () => {});
      await Bun.sleep(0);

      expect(ran).toEqual([
        ["thaw", "parked"],
        ["local-review", "clear", "--ws", "parked"],
      ]);
    } finally {
      withState((s) => {
        delete s.workspaces.parked;
      });
    }
  });

  test("a second key while a child runs is ignored", async () => {
    withState((s) => {
      s.workspaces.parked = workspace({ iceboxed: { since: "2026-12-11T11:00:00Z", reason: IceboxReason.LocalReview } });
    });

    try {
      const ran: string[][] = [];
      const finish: (() => void)[] = [];
      const controller = createLocalReviewController((args) => new Promise((resolve) => void (ran.push([...args]), finish.push(() => resolve("")))));
      controller.reload();
      controller.key("enter", () => {});
      controller.key("enter", () => {});
      expect(ran).toHaveLength(1);
      expect(strip(controller.lines(8, 70).join("\n"))).toContain("thawing parked");
      finish.forEach((f) => f());
      await Bun.sleep(0);
      expect(strip(controller.lines(8, 70).join("\n"))).not.toContain("thawing parked");
    } finally {
      withState((s) => {
        delete s.workspaces.parked;
      });
    }
  });
});

describe("badge", () => {
  test("one icon per workspace awaiting review", () => {
    expect(localReviewBadgeOf(2).icons).toHaveLength(2);
    expect(localReviewBadgeOf(0).icons).toEqual([]);
  });
});

const ask = (question: string, header = "Next"): HookInput => ({ cwd: "/w/ws1/app", tool_name: "AskUserQuestion", tool_input: { questions: [{ question, header, options: [] }] } });
const ctx = { root: "/w", ws: "ws1", home: "/home/u", agent: AgentKind.Claude };

describe("ship questions", () => {
  test.each(["Ready to ship?", "Shall I ship now?", "The work is done. Ship it?", "Should I open a PR now?", "Ready to push this branch? Push it?", "Raise the draft PR?", "Create a pull request for review?"])("%s asks to ship", (q) => {
    expect(asksToShip(ask(q).tool_input!)).toBe(true);
  });

  test.each(["Which test framework should I use?", "Approve the plan?", "Split this item into slices?", "Which ship date fits the release?", "Which shipping provider should checkout default to?", "Should we ship the flag on for all regions?"])("%s does not", (q) => {
    expect(asksToShip(ask(q).tool_input!)).toBe(false);
  });

  test("the guard refuses a ship question while the workspace awaits no review", () => {
    expect(check(ask("Ship it?"), { ...ctx, shipAsk: true })).toBe(SHIP_ASK_REASON);
  });

  test("the guard lets it through once the work is marked, and lets other questions through", () => {
    expect(check(ask("Ship it?"), { ...ctx, shipAsk: false })).toBeUndefined();
    expect(check(ask("Ship it?"), ctx)).toBeUndefined();
    expect(check(ask("Which framework?"), { ...ctx, shipAsk: true })).toBeUndefined();
  });
});
