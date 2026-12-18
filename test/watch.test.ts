import { describe, expect, test } from "bun:test";
import type { AgentState } from "../src/agent-state";
import { defaultWatchConfig, type WatchConfig } from "../src/project-config";
import { DraftHold } from "../src/ci-hold";
import type { PrRow } from "../src/pr-rows";
import type { ReviewEnv, State, WatchEntry, WorkspaceState } from "../src/state";
import {
  enrollEntry,
  idleExpired,
  markFired,
  newBotActivity,
  retryHeld,
  WATCH_RETRY_MS,
  promptFor,
  TriggerKind,
  triggersFor,
  watchedClaims,
  PUSH_AND_STOP,
  watchedWorkspaces,
  watchKey,
  manualTriggers,
  OPEN_GATE,
  rearmFired,
  toggleWatch,
  watchMarks,
  WatchMark,
} from "../src/watch";
import { freshRows, holderOf, openPrRow, takeWatchLock, wakeWatched, WATCH_ROWS_MAX_AGE_MS, type WatchDeps, watchTick } from "../src/watch-run";
import { writePrList } from "../src/prlist-data";
import { cover } from "../src/stack";
import { MAX_PAGE_SIZE } from "../src/prlist-probe";
import { readState, withState } from "../src/state";
import { CONTEXT_VERSION, type PrContext } from "../src/pr-context";
import { claimWatch, WATCH_STARTUP_MS, WATCH_TICK_MS } from "../src/watch-trigger";

const BOTS = defaultWatchConfig().bots;
const T0 = "2026-12-01T00:00:00.000Z";
const T1 = "2026-12-01T01:00:00.000Z";
const T2 = "2026-12-01T02:00:00.000Z";
const T0_MS = Date.parse(T0);

/** A watched PR, as `enroll` writes one. */
const entryFor = (over: Partial<WatchEntry> = {}): WatchEntry => ({ repo: "app", slug: "acme/app", branch: "feat/1-x", pr: 7, ws: "ws1", since: T0, noticedAt: T0, ...over });

/** The @prs row of `entry`'s PR, open and quiet. */
const rowFor = (entry: WatchEntry, over: Partial<PrRow> = {}): PrRow => ({
  repo: entry.slug,
  number: entry.pr,
  title: "x",
  url: `https://github.com/${entry.slug}/pull/${entry.pr}`,
  author: "me",
  draft: false,
  updatedAt: T0,
  mergeable: "MERGEABLE",
  ci: "success",
  head: "h1",
  ...over,
});

/** An empty bundle of `acme/app#7`. */
const contextOf = (): PrContext => ({
  v: CONTEXT_VERSION,
  slug: "acme/app",
  pr: 7,
  title: "x",
  state: "OPEN",
  url: "https://github.com/acme/app/pull/7",
  headSha: "h1",
  baseRef: "main",
  baseSha: "b1",
  mergeable: "MERGEABLE",
  mergeStateStatus: "CLEAN",
  checks: "SUCCESS",
  updatedAt: T0,
  builtAt: T0_MS,
  key: "k",
  threads: [],
  reviews: [],
  requested: [],
  rows: [],
  failing: [],
  conflict: { known: true, behind: 0, ahead: 1, conflicts: false, files: [] },
  truncated: [],
});

/** A workspace holding `entry`'s branch with its PR. */
const workspaceFor = (entry: WatchEntry, over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: T0, repos: { [entry.repo]: { branch: entry.branch, pr: entry.pr } }, ...over });

describe("triggers", () => {
  test("a bot's review or comment after the notice fires once; the author's own and a human's do not", () => {
    const entry = entryFor();
    expect(newBotActivity({ activity: { coderabbitai: T1, alice: T2 } }, BOTS, T0)).toEqual({ login: "coderabbitai", at: T1 });
    expect(triggersFor(entry, rowFor(entry, { activity: { "copilot-pull-request-reviewer": T1 } }), BOTS).map((t) => t.kind)).toEqual([TriggerKind.Feedback]);
    expect(triggersFor(entry, rowFor(entry, { activity: { alice: T1, coderabbitai: T0 } }), BOTS)).toEqual([]);
  });

  test("a conflict and failed CI fire once per head commit", () => {
    const entry = entryFor();
    const row = rowFor(entry, { mergeable: "CONFLICTING", ci: "failure", head: "h2" });
    const triggers = triggersFor(entry, row, BOTS);
    expect(triggers.map((t) => t.kind)).toEqual([TriggerKind.Conflict, TriggerKind.Ci]);
    const fired = markFired(entry, triggers, T1);
    expect(triggersFor(fired, row, BOTS)).toEqual([]);
    expect(triggersFor(fired, { ...row, head: "h3" }, BOTS).map((t) => t.kind)).toEqual([TriggerKind.Conflict, TriggerKind.Ci]);
  });

  test("a held draft fires no conflict or CI trigger, but bot feedback still fires", () => {
    const entry = entryFor();
    const row = rowFor(entry, { draft: true, mergeable: "CONFLICTING", ci: "failure", botThreads: 1 });
    expect(triggersFor(entry, row, BOTS, { ...OPEN_GATE, draft: DraftHold.Held }).map((t) => t.kind)).toEqual([TriggerKind.Feedback]);
    expect(triggersFor(entry, row, BOTS, OPEN_GATE).map((t) => t.kind)).toEqual([TriggerKind.Feedback, TriggerKind.Conflict, TriggerKind.Ci]);
  });

  test("a CI failure made only of checks red on the default branch fires nothing; one of the PR's own does", () => {
    const entry = entryFor();
    const gate = { ...OPEN_GATE, mainFailing: ["e2e"] };
    expect(triggersFor(entry, rowFor(entry, { ci: "failure", failing: ["e2e"] }), BOTS, gate)).toEqual([]);
    expect(triggersFor(entry, rowFor(entry, { ci: "failure", failing: ["e2e", "lint"] }), BOTS, gate).map((t) => t.kind)).toEqual([TriggerKind.Ci]);
    expect(triggersFor(entry, rowFor(entry, { ci: "failure" }), BOTS, gate).map((t) => t.kind)).toEqual([TriggerKind.Ci]);
    expect(triggersFor(entry, rowFor(entry, { ci: "failure", failing: ["e2e"], checksCut: true }), BOTS, gate).map((t) => t.kind)).toEqual([TriggerKind.Ci]);
  });

  test("feedback moves the notice on and keeps the heads already fired", () => {
    const entry = entryFor({ fired: { ci: "h1" } });
    const fired = markFired(entry, [{ kind: TriggerKind.Feedback, key: T1, why: "coderabbitai reviewed or commented" }], T2);
    expect(fired).toMatchObject({ noticedAt: T2, fired: { ci: "h1" }, firedAt: T2, firedFor: "coderabbitai reviewed or commented" });
  });

  test("the prompt sends feedback to resolve-feedback, a conflict to merge-main, failed CI to a fix", () => {
    const url = "https://github.com/acme/app/pull/7";
    const fb = { kind: TriggerKind.Feedback, key: T1, why: "a bot commented" };
    const conflict = { kind: TriggerKind.Conflict, key: "h", why: "merge conflict" };
    const ci = { kind: TriggerKind.Ci, key: "h", why: "CI failed" };
    expect(promptFor([fb, ci], url)).toStartWith(`/resolve-feedback ${url} (overbridge watch: a bot commented, CI failed`);
    expect(promptFor([conflict, ci], url)).toStartWith("/merge-main (overbridge watch: merge conflict, CI failed");
    expect(promptFor([ci], url)).toContain("overbridge pr checks");
  });

  test("every task ends at the push, after the digest", () => {
    const url = "https://github.com/acme/app/pull/7";
    const kinds = [TriggerKind.Feedback, TriggerKind.Conflict, TriggerKind.Ci].map((kind) => [{ kind, key: "h", why: kind }]);

    expect(PUSH_AND_STOP).toBe("Then push and stop.");

    for (const triggers of kinds) {
      expect(promptFor(triggers, url)).toEndWith(" Then push and stop.");
      expect(promptFor(triggers, url, "Facts: x.")).toEndWith("Facts: x. Then push and stop.");
    }
  });

  test("a task for another stack layer says to move to it first", () => {
    const prompt = promptFor([{ kind: TriggerKind.Ci, key: "h", why: "CI failed" }], "u", undefined, { repo: "app", branch: "feat/3-top" });

    expect(prompt).toContain("`feat/3-top` is a layer of your stack");
    expect(prompt).toContain("`gh stack up`");
    expect(prompt).toEndWith("Then push and stop.");
  });
});

describe("rules", () => {
  test("idle expires only at rest and past the limit", () => {
    expect(idleExpired("done", T0_MS, T0_MS + 10 * 60_000, 10)).toBe(true);
    expect(idleExpired("done", T0_MS, T0_MS + 9 * 60_000, 10)).toBe(false);
    expect(idleExpired("busy", T0_MS, T0_MS + 60 * 60_000, 10)).toBe(false);
    expect(idleExpired("waiting", T0_MS, T0_MS + 60 * 60_000, 10)).toBe(false);
    expect(idleExpired("done", undefined, T0_MS, 10)).toBe(false);
  });

  test("every claimed branch with a PR is watched", () => {
    const entry = entryFor();
    expect(watchedClaims(workspaceFor(entry))).toEqual([{ repo: "app", branch: "feat/1-x", pr: 7 }]);
    expect(watchedClaims({ created: T0, repos: { app: { branch: "b" } } })).toEqual([]);
    expect(watchedClaims({ created: T0, repos: { app: { branch: "b", pr: 1 }, lib: { branch: "c", pr: 2 } } })).toEqual([
      { repo: "app", branch: "b", pr: 1 },
      { repo: "lib", branch: "c", pr: 2 },
    ]);
  });

  test("enrolling again keeps the first watch time and never moves the notice back", () => {
    const old = entryFor({ noticedAt: T2 });
    const fresh = { repo: "app", slug: "acme/app", branch: "feat/1-x", pr: 7, ws: "ws1" };
    expect(enrollEntry(old, fresh, T2, T1)).toMatchObject({ since: T0, noticedAt: T2 });
    expect(enrollEntry(undefined, fresh, T2, T1)).toMatchObject({ since: T2, noticedAt: T1 });
  });

  test("a turn a conflict or CI trigger started does not move the notice past bot activity it never read", () => {
    const fresh = { repo: "app", slug: "acme/app", branch: "feat/1-x", pr: 7, ws: "ws1" };
    const base = entryFor({ noticedAt: T0 });
    const ci = markFired(base, [{ kind: TriggerKind.Ci, key: "h1", why: "CI failed" }], T1);
    expect(ci).toMatchObject({ noticedAt: T0, feedbackFired: false });

    const after = enrollEntry(ci, fresh, T2, T2);
    expect(after).toMatchObject({ noticedAt: T0, turnStartedAt: T2 });

    const botAt = "2026-12-01T01:30:00.000Z";
    expect(T0 < botAt && botAt < T2).toBe(true);
    expect(triggersFor(after, rowFor(after, { activity: { coderabbitai: botAt } }), BOTS).map((t) => t.kind)).toEqual([TriggerKind.Feedback]);
  });

  test("a turn a feedback trigger started, and the ship turn, move the notice to the turn start", () => {
    const fresh = { repo: "app", slug: "acme/app", branch: "feat/1-x", pr: 7, ws: "ws1" };
    const fb = markFired(entryFor({ noticedAt: T0 }), [{ kind: TriggerKind.Feedback, key: T1, why: "bot" }, { kind: TriggerKind.Ci, key: "h", why: "CI failed" }], T1);
    expect(enrollEntry(fb, fresh, T2, T2)).toMatchObject({ noticedAt: T2, turnStartedAt: T2 });
    // the ship turn: no earlier fire, so the notice is its start and bot activity after the stop fires
    expect(enrollEntry(undefined, fresh, T2, T1)).toMatchObject({ noticedAt: T1 });
    // a turn that began before the fire it precedes is not the fire's turn
    expect(enrollEntry(markFired(entryFor({ noticedAt: T0 }), [{ kind: TriggerKind.Ci, key: "h", why: "CI failed" }], T2), fresh, T2, T1)).toMatchObject({ noticedAt: T1 });
  });

  test("hold-back edges: a fire at the turn start holds, a legacy entry and a newer enrolled turn do not", () => {
    const fresh = { repo: "app", slug: "acme/app", branch: "feat/1-x", pr: 7, ws: "ws1" };
    const ci = markFired(entryFor({ noticedAt: T0 }), [{ kind: TriggerKind.Ci, key: "h", why: "CI failed" }], T1);
    expect(enrollEntry(ci, fresh, T2, T1)).toMatchObject({ noticedAt: T0 });
    // saved before feedbackFired existed: keep the old behaviour
    expect(enrollEntry(entryFor({ noticedAt: T0, firedAt: T1 }), fresh, T2, T2)).toMatchObject({ noticedAt: T2 });
    // an enrolled turn never moves turnStartedAt back
    expect(enrollEntry(entryFor({ noticedAt: T2, turnStartedAt: T2 }), fresh, T2, T1)).toMatchObject({ turnStartedAt: T2 });
  });

  test("only a workspace on the watched branch is watching", () => {
    const live = entryFor();
    const gone = entryFor({ ws: "ws2", pr: 8 });
    const moved = entryFor({ ws: "ws3", pr: 9 });

    const state = {
      watching: { a: live, b: gone, c: moved },
      workspaces: { ws1: workspaceFor(live), ws3: { created: T0, repos: { app: { branch: "other" } } } },
    };

    expect([...watchedWorkspaces(state)]).toEqual(["ws1"]);
  });
});

/** A fake world for one tick: the state lives in memory and every action is recorded. */
function world(opts: { state: State; rows?: PrRow[] | undefined; complete?: boolean; covers?: boolean; agents?: Record<string, { state: AgentState | undefined; atMs?: number; turnStartMs?: number }>; failDelivery?: string; stacks?: Record<string, string[]>; clean?: boolean; prsOpen?: boolean; focused?: string; config?: Partial<WatchConfig>; registered?: boolean; context?: PrContext; hasAgentPane?: (ws: string) => boolean; mainFailing?: string[]; holder?: string; proposals?: Record<string, number> }) {
  let state = structuredClone(opts.state);
  const removed: string[] = [];
  const delivered: { ws: string; prompt: string }[] = [];

  const deps: WatchDeps = {
    config: () => ({ ...defaultWatchConfig(), ...opts.config }),
    state: () => state,
    rows: () => (opts.rows ? { rows: opts.rows, complete: opts.complete ?? true, covers: () => opts.covers ?? true } : undefined),
    agent: (ws) => ({ state: opts.agents?.[ws]?.state, atMs: opts.agents?.[ws]?.atMs, turnStartMs: opts.agents?.[ws]?.turnStartMs }),
    clean: () => opts.clean ?? true,
    cache: () => ({ prsOpen: opts.prsOpen ?? true }),
    slug: (repo) => `acme/${repo}`,
    repoOf: (slug) => (opts.registered === false ? undefined : slug.split("/")[1]),
    layers: (_repo, branch) => Object.values(opts.stacks ?? {}).find((layers) => layers.includes(branch)) ?? [],
    hasAgentPane: opts.hasAgentPane ?? (() => true),
    focused: () => opts.focused,
    remove: (ws) => {
      removed.push(ws);

      return undefined;
    },
    context: (slug, pr) => (opts.context && opts.context.slug === slug && opts.context.pr === pr ? { bundle: opts.context, file: "/meta/pr-context/acme-app-7.json" } : undefined),
    deliver: (entry, prompt) => {
      if (opts.failDelivery) {
        throw new Error(opts.failDelivery);
      }

      delivered.push({ ws: entry.ws, prompt });

      return "sent";
    },
    update: (fn) => {
      const next = structuredClone(state);
      fn(next);
      state = next;
    },
    now: () => T0_MS + 60 * 60_000,
    log: () => undefined,
    holder: () => opts.holder,
    openProposals: (ws) => opts.proposals?.[ws] ?? 0,
    mainRed: (slugs) => new Map(opts.mainFailing ? slugs.map((s) => [s, { branch: "main", failing: opts.mainFailing! }]) : []),
  };

  return { deps, removed, delivered, state: () => state };
}

describe("watchTick", () => {
  const entry = entryFor();
  const key = watchKey(entry.slug, entry.pr);

  test("a workspace whose agent stopped with its PR open and nothing unsaved is watched from the start of its last turn", () => {
    const w = world({ state: { version: 1, workspaces: { ws1: workspaceFor(entry) }, watchSince: T0_MS }, rows: [rowFor(entry)], agents: { ws1: { state: "done", atMs: T0_MS + 90 * 60_000, turnStartMs: T0_MS + 60 * 60_000 } } });
    expect(watchTick(w.deps).enrolled).toEqual([key]);
    expect(w.state().watching?.[key]).toMatchObject({ ws: "ws1", branch: "feat/1-x", noticedAt: T1 });
    expect(w.state().watching?.[key]?.listed).toBeUndefined();
    expect(watchTick(w.deps).enrolled).toEqual([]);
  });

  test("only agents that stop after the watch first ran are watched, so turning it on sweeps nothing old", () => {
    const w = world({ state: { version: 1, workspaces: { ws1: workspaceFor(entry) } }, agents: { ws1: { state: "done", atMs: T0_MS } } });
    expect(watchTick(w.deps).enrolled).toEqual([]);
    expect(w.state().watchSince).toBe(T0_MS + 60 * 60_000);
  });

  test("a PR the user stopped watching is not watched; the resolved agent kind is kept", () => {
    const base = { state: { version: 1 as const, workspaces: { ws1: workspaceFor(entry) }, watchSince: T0_MS }, rows: [rowFor(entry)], agents: { ws1: { state: "done" as const, atMs: T0_MS } } };
    expect(watchTick(world({ ...base, state: { ...base.state, unwatched: [key] } }).deps).enrolled).toEqual([]);
    const w = world(base);
    watchTick(w.deps);
    expect(w.state().watching?.[key]?.agent).toBe("claude");
  });

  test("a three-layer stack in one workspace is woken for whichever layer's CI fails, told to move to it", () => {
    const layers = ["feat/1-base", "feat/2-mid", "feat/3-top"];
    const mid = entryFor({ branch: "feat/2-mid", pr: 12 });
    const rows = layers.map((branch, i) => rowFor(entryFor({ branch, pr: 11 + i }), { branch, ci: i === 2 ? "failure" : "success", head: `h${i}` }));
    const w = world({ state: { version: 1, workspaces: { ws1: workspaceFor(mid) } }, rows, stacks: { app: layers }, agents: { ws1: { state: "done", atMs: T0_MS } } });

    const report = watchTick(w.deps);

    expect(report.enrolled.toSorted()).toEqual([11, 12, 13].map((pr) => watchKey("acme/app", pr)));
    expect(Object.values(w.state().watching ?? {}).map((e) => [e.ws, e.branch])).toEqual(layers.map((b) => ["ws1", b]));
    expect(w.delivered).toEqual([{ ws: "ws1", prompt: expect.stringContaining("`feat/3-top` is a layer of your stack") }]);
    expect(w.delivered[0]?.prompt).toContain("/pull/13");

    // the other layers stay watched while HEAD sits on the middle one
    const second = watchTick(w.deps);
    expect(Object.keys(w.state().watching ?? {})).toHaveLength(3);
    expect(second.dropped).toEqual([]);
  });

  test("a workspace with two claimed branches has both PRs watched, and either one's failure wakes it", () => {
    const app = entryFor();
    const lib = entryFor({ repo: "lib", slug: "acme/lib", branch: "feat/1-y", pr: 8 });
    const ws1: WorkspaceState = { created: T0, repos: { app: { branch: app.branch, pr: app.pr }, lib: { branch: lib.branch, pr: lib.pr } } };
    const w = world({ state: { version: 1, workspaces: { ws1 }, watchSince: T0_MS }, rows: [rowFor(app), rowFor(lib, { ci: "failure" })], agents: { ws1: { state: "done", atMs: T0_MS } } });

    expect(watchTick(w.deps).enrolled.toSorted()).toEqual([watchKey("acme/app", 7), watchKey("acme/lib", 8)]);
    expect(w.state().watching?.[watchKey("acme/lib", 8)]?.listed).toBeUndefined();
    expect(w.delivered).toEqual([{ ws: "ws1", prompt: expect.stringContaining("acme/lib/pull/8") }]);
  });
});

describe("watchTick, stacks and removal", () => {
  const entry = entryFor();
  const key = watchKey(entry.slug, entry.pr);

  test("two failing PRs of one workspace send one task per tick; the other fires on the next", () => {
    const app = entryFor();
    const lib = entryFor({ repo: "lib", slug: "acme/lib", branch: "feat/1-y", pr: 8 });
    const ws1: WorkspaceState = { created: T0, repos: { app: { branch: app.branch, pr: app.pr }, lib: { branch: lib.branch, pr: lib.pr } } };
    const state: State = { version: 1, workspaces: { ws1 }, watching: { [watchKey("acme/app", 7)]: app, [watchKey("acme/lib", 8)]: lib } };
    const w = world({ state, rows: [rowFor(app, { ci: "failure" }), rowFor(lib, { ci: "failure" })], agents: { ws1: { state: "done", atMs: T0_MS + 59 * 60_000 } } });

    watchTick(w.deps);
    expect(w.delivered).toHaveLength(1);

    watchTick(w.deps);
    expect(w.delivered.map((d) => /pull\/(\d+)/.exec(d.prompt)?.[1]).toSorted()).toEqual(["7", "8"]);
  });

  test("an idle workspace with several watched PRs is removed once, and kept while any of them is paused", () => {
    const app = entryFor();
    const lib = entryFor({ repo: "lib", slug: "acme/lib", branch: "feat/1-y", pr: 8 });
    const ws1: WorkspaceState = { created: T0, repos: { app: { branch: app.branch, pr: app.pr }, lib: { branch: lib.branch, pr: lib.pr } } };
    const idle = { ws1: { state: "done" as const, atMs: T0_MS } };
    const watching = (libEntry: WatchEntry) => ({ [watchKey("acme/app", 7)]: app, [watchKey("acme/lib", 8)]: libEntry });

    expect(watchTick(world({ state: { version: 1, workspaces: { ws1 }, watching: watching(lib) }, agents: idle }).deps).removed).toEqual(["ws1"]);
    expect(watchTick(world({ state: { version: 1, workspaces: { ws1 }, watching: watching({ ...lib, paused: T0 }) }, agents: idle }).deps).removed).toEqual([]);
  });

  test("a claimed PR missing from the @prs list (someone else opened it) is never watched", () => {
    const other = rowFor(entryFor({ pr: 99 }), { branch: "b" });
    const w = world({ state: { version: 1, workspaces: { ws1: workspaceFor(entry) }, watchSince: T0_MS }, rows: [other], agents: { ws1: { state: "done", atMs: T0_MS } } });

    watchTick(w.deps);
    expect(w.state().watching?.[key]).toBeUndefined();
  });

  test("an agent whose state is unknown is never treated as idle", () => {
    const state: State = { version: 1, workspaces: { ws1: workspaceFor(entry) }, watching: { [key]: entry } };
    expect(watchTick(world({ state, agents: { ws1: { state: undefined, atMs: T0_MS } } }).deps).removed).toEqual([]);
  });

  test("unsaved work, a busy agent or a merged PR is not watched", () => {
    const base = { state: { version: 1 as const, workspaces: { ws1: workspaceFor(entry) }, watchSince: T0_MS }, agents: { ws1: { state: "done" as const, atMs: T0_MS } } };
    expect(watchTick(world({ ...base, clean: false }).deps).enrolled).toEqual([]);
    expect(watchTick(world({ ...base, agents: { ws1: { state: "busy" } } }).deps).enrolled).toEqual([]);
    expect(watchTick(world({ ...base, prsOpen: false }).deps).enrolled).toEqual([]);
  });

  test("a watched workspace idle past the limit is removed, unless it is in view", () => {
    const state: State = { version: 1, workspaces: { ws1: workspaceFor(entry) }, watching: { [key]: entry } };
    const idle = { ws1: { state: "done" as const, atMs: T0_MS } };
    expect(watchTick(world({ state, agents: idle }).deps).removed).toEqual(["ws1"]);
    expect(watchTick(world({ state, agents: idle, focused: "ws1" }).deps).removed).toEqual([]);
    expect(watchTick(world({ state, agents: idle, proposals: { ws1: 3 } }).deps).removed).toEqual([]);
    expect(watchTick(world({ state, agents: { ws1: { state: "done", atMs: T0_MS + 55 * 60_000 } } }).deps).removed).toEqual([]);
  });
});

describe("watchTick, delivery and retries", () => {
  const entry = entryFor();
  const key = watchKey(entry.slug, entry.pr);

  test("a trigger on a removed workspace's PR is delivered, then marked fired", () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: entry } };
    const w = world({ state, rows: [rowFor(entry, { ci: "failure" })] });
    expect(watchTick(w.deps).fired.map((f) => f.outcome)).toEqual(["sent"]);
    expect(w.delivered[0]?.ws).toBe("ws1");
    expect(w.state().watching?.[key]?.fired).toEqual({ ci: "h1" });
    expect(watchTick(w.deps).fired).toEqual([]);
  });

  test("a draft untouched past draft-hold-hours is left alone until its hold lifts", () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: entry } };
    const dayOld = new Date(T0_MS - 24 * 60 * 60_000).toISOString();
    const stale = rowFor(entry, { draft: true, ci: "failure", mergeable: "CONFLICTING", headPushedAt: dayOld });
    expect(watchTick(world({ state, rows: [stale] }).deps).fired).toEqual([]);
    expect(watchTick(world({ state, rows: [{ ...stale, headPushedAt: T0 }] }).deps).fired).toHaveLength(1);
    expect(watchTick(world({ state, rows: [{ ...stale, draft: false }] }).deps).fired).toHaveLength(1);
    expect(watchTick(world({ state, rows: [stale], config: { draftHoldHours: 0 } }).deps).fired).toHaveLength(1);
  });

  test("CI red only where the default branch is red wakes no one", () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: entry } };
    const rows = [rowFor(entry, { ci: "failure", failing: ["e2e"] })];
    expect(watchTick(world({ state, rows, mainFailing: ["e2e"] }).deps).fired).toEqual([]);
    expect(watchTick(world({ state, rows, mainFailing: ["lint"] }).deps).fired).toHaveLength(1);
    expect(watchTick(world({ state, rows, mainFailing: ["e2e"], config: { skipMainRed: false } }).deps).fired).toHaveLength(1);
  });

  test("a running or asking agent finishes first; the trigger fires on a later tick", () => {
    const state: State = { version: 1, workspaces: { ws1: workspaceFor(entry) }, watching: { [key]: entry } };
    const w = world({ state, rows: [rowFor(entry, { mergeable: "CONFLICTING" })], agents: { ws1: { state: "waiting" } } });
    expect(watchTick(w.deps).fired).toEqual([]);
    expect(w.state().watching?.[key]?.fired).toBeUndefined();
  });

  test("a failed delivery leaves the trigger unfired and waits WATCH_RETRY_MS before trying again", () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: entry } };
    const w = world({ state, rows: [rowFor(entry, { ci: "failure" })], failDelivery: "branch claimed elsewhere" });
    expect(watchTick(w.deps).fired[0]?.outcome).toStartWith("failed: branch claimed elsewhere");
    expect(w.state().watching?.[key]).toMatchObject({ failure: "branch claimed elsewhere", failedAt: T1 });
    expect(w.state().watching?.[key]?.fired).toBeUndefined();
    expect(watchTick(w.deps).fired).toEqual([]);
    expect(retryHeld({ failedAt: T1 }, T0_MS + 60 * 60_000 + WATCH_RETRY_MS)).toBe(false);
  });

  test("an iceboxed or departing workspace is neither removed nor sent a task", () => {
    const iced: State = { version: 1, workspaces: { ws1: workspaceFor(entry, { iceboxed: { since: T0 } }) }, watching: { [key]: entry } };
    const w = world({ state: iced, rows: [rowFor(entry, { ci: "failure" })], agents: { ws1: { state: "done", atMs: T0_MS } } });
    expect(watchTick(w.deps)).toMatchObject({ removed: [], fired: [] });
  });

  test("a PR the list showed before and no longer does is dropped; an incomplete, stale or never-seen one is kept", () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: { ...entry, seen: true } } };
    expect(watchTick(world({ state, rows: [] }).deps).dropped).toEqual([key]);
    expect(watchTick(world({ state: { ...state, watching: { [key]: entry } }, rows: [] }).deps).dropped).toEqual([]);
    expect(watchTick(world({ state, rows: [], complete: false }).deps).dropped).toEqual([]);
    expect(watchTick(world({ state, rows: [], covers: false }).deps).dropped).toEqual([]);
    expect(watchTick(world({ state, rows: undefined }).deps).dropped).toEqual([]);
  });

  test("an entry whose workspace moved to another branch is dropped", () => {
    const state: State = { version: 1, workspaces: { ws1: { created: T0, repos: { app: { branch: "other" } } } }, watching: { [key]: entry } };
    expect(watchTick(world({ state }).deps).dropped).toEqual([key]);
  });

  test("watch.enabled false does nothing", () => {
    const state: State = { version: 1, workspaces: { ws1: workspaceFor(entry) }, watching: { [key]: entry } };
    const w = world({ state, agents: { ws1: { state: "done", atMs: T0_MS } }, rows: [rowFor(entry, { ci: "failure" })], config: { enabled: false } });
    expect(watchTick(w.deps)).toEqual({ enrolled: [], removed: [], fired: [], dropped: [], notWatched: [], nudged: [], stuck: [], thawed: [], duplicates: [] });
  });
});

describe("watching from @prs", () => {
  const entry = entryFor();
  const key = watchKey(entry.slug, entry.pr);
  const paused = { ...entry, paused: T0 };
  const idle = { ws1: { state: "done" as const, atMs: T0_MS } };

  test("a paused PR fires nothing, keeps its idle workspace and leaves the Watching section; an unpaused one is removed", () => {
    const state: State = { version: 1, workspaces: { ws1: workspaceFor(entry) }, watching: { [key]: paused }, watchSince: T0_MS };
    const w = world({ state, rows: [rowFor(entry, { ci: "failure" })], agents: idle });
    expect(watchTick(w.deps)).toMatchObject({ enrolled: [], removed: [], fired: [] });
    expect(w.state().watching?.[key]?.fired).toBeUndefined();
    expect(watchedWorkspaces(state)).toEqual(new Set());
    expect(watchTick(world({ state: { ...state, watching: { [key]: entry } }, agents: idle }).deps).removed).toEqual(["ws1"]);
  });

  test("a paused entry stored under another spelling of the owner still blocks enrollment, and no second entry appears", () => {
    const upper = watchKey("Acme/app", 7);
    const state: State = { version: 1, workspaces: { ws1: workspaceFor(entry) }, watching: { [upper]: { ...paused, slug: "Acme/app" } }, watchSince: T0_MS };
    const w = world({ state, agents: { ws1: { state: "done", atMs: T0_MS + 30 * 60_000 } } });
    expect(watchTick(w.deps).enrolled).toEqual([]);
    expect(Object.keys(w.state().watching ?? {})).toEqual([upper]);
  });

  test("a paused PR that closed is still dropped", () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: { ...paused, seen: true } } };
    expect(watchTick(world({ state, rows: [] }).deps).dropped).toEqual([key]);
  });

  test("toggle pauses, then resumes, matching the key without case", () => {
    const s: State = { version: 1, workspaces: {}, watching: { [key]: entry } };
    expect(toggleWatch(s, "ACME/app", 7, T1)).toBe(`paused watching ${key}`);
    expect(s.watching?.[key]?.paused).toBe(T1);
    expect(toggleWatch(s, "acme/app", 7, T2)).toBe(`watching ${key} again`);
    expect(s.watching?.[key]).toEqual(entry);
  });

  test("toggle on an opted-out PR lets enrollment take it again; on any other PR it changes nothing", () => {
    const s: State = { version: 1, workspaces: {}, unwatched: [key, "o/x#1"] };
    expect(toggleWatch(s, "Acme/app", 7, T1)).toContain("watched again once its workspace finishes");
    expect(s.unwatched).toEqual(["o/x#1"]);
    expect(toggleWatch(s, "o/y", 2, T1)).toContain("is not watched");
    expect(s.watching).toBeUndefined();
  });

  test("marks show which rows are watched and which are paused", () => {
    const other = entryFor({ pr: 8 });
    const marks = watchMarks({ watching: { [key]: entry, [watchKey("acme/app", 8)]: { ...other, paused: T0 } } }, [rowFor(entry), rowFor(other), rowFor(entryFor({ pr: 9 }))]);
    expect([...marks.values()]).toEqual([WatchMark.Watching, WatchMark.Paused]);
  });

  test("a wake sends a conflict or failed CI when the PR has them and its head is known, else a feedback pass", () => {
    expect(manualTriggers(rowFor(entry, { mergeable: "CONFLICTING", ci: "failure" })).map((t) => t.kind)).toEqual([TriggerKind.Conflict, TriggerKind.Ci]);
    expect(manualTriggers(rowFor(entry)).map((t) => t.kind)).toEqual([TriggerKind.Feedback]);
    expect(manualTriggers(rowFor(entry, { ci: "failure", head: undefined })).map((t) => t.kind)).toEqual([TriggerKind.Feedback]);
  });

  test("the open row is found without case, and a merged row is not", () => {
    const rows = [rowFor(entry, { merged: true }), rowFor(entry, { mergeable: "CONFLICTING" })];
    expect(openPrRow(rows, "ACME/app", 7)?.mergeable).toBe("CONFLICTING");
    expect(openPrRow([rowFor(entry, { merged: true })], "acme/app", 7)).toBeUndefined();
  });
});

describe("watching from @prs, wake and tasks", () => {
  const entry = entryFor();
  const key = watchKey(entry.slug, entry.pr);
  const paused = { ...entry, paused: T0 };

  test("wake delivers now, even while paused, and marks the triggers fired so the tick does not repeat them", () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: paused } };
    const w = world({ state });
    expect(wakeWatched(w.deps, "acme/app", 7, rowFor(entry, { ci: "failure" }))).toBe(`${key}: sent`);
    expect(w.delivered[0]?.ws).toBe("ws1");
    expect(w.state().watching?.[key]).toMatchObject({ fired: { ci: "h1" }, firedFor: "CI failed", paused: T0 });
  });

  test("a task carries the digest of a bundle of the head that fired, and the plain task otherwise", () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: entry } };
    const held: PrContext = { ...contextOf(), headSha: "h1", builtAt: T0_MS + 60 * 60_000 - 30_000, failing: [{ name: "build", state: "FAILURE", link: "l", logTail: "boom" }] };
    const withBundle = world({ state, rows: [rowFor(entry, { ci: "failure" })], context: held });
    watchTick(withBundle.deps);
    expect(withBundle.delivered[0]?.prompt).toContain("Failing checks (1): build.");
    expect(withBundle.delivered[0]?.prompt).toContain("/meta/pr-context/acme-app-7.json");

    // a bundle read before the PR last changed predates what fired
    const behind = world({ state, rows: [rowFor(entry, { ci: "failure", updatedAt: T2 })], context: held });
    watchTick(behind.deps);
    expect(behind.delivered[0]?.prompt).not.toContain("Bundle read");

    const older = world({ state, rows: [rowFor(entry, { ci: "failure" })], context: { ...held, headSha: "h0" } });
    watchTick(older.deps);
    expect(older.delivered[0]?.prompt).toBe(promptFor([{ kind: TriggerKind.Ci, key: "h1", why: "CI failed" }], "https://github.com/acme/app/pull/7"));

    const none = world({ state, rows: [rowFor(entry, { ci: "failure" })] });
    watchTick(none.deps);
    expect(none.delivered[0]?.prompt).not.toContain("Bundle read");
  });

  test("every kind of task carries the digest just before the closing push-and-stop line, and none changes without one", () => {
    const url = "https://github.com/acme/app/pull/7";
    const fb = { kind: TriggerKind.Feedback, key: T1, why: "a bot commented" };
    const conflict = { kind: TriggerKind.Conflict, key: "h", why: "merge conflict" };
    const ci = { kind: TriggerKind.Ci, key: "h", why: "CI failed" };

    for (const triggers of [[fb], [conflict], [ci]]) {
      const plain = promptFor(triggers, url);
      expect(promptFor(triggers, url, "DIGEST")).toBe(plain.replace(` ${PUSH_AND_STOP}`, ` DIGEST ${PUSH_AND_STOP}`));
      expect(promptFor(triggers, url, undefined)).toBe(plain);
    }

    expect(promptFor([fb], url, "DIGEST")).toStartWith(`/resolve-feedback ${url} (overbridge watch: a bot commented on ${url}). DIGEST ${PUSH_AND_STOP}`);
    expect(promptFor([conflict], url, "DIGEST")).toStartWith("/merge-main (overbridge watch: merge conflict");
  });

  test("a wake carries the digest too, and a bundle read that throws sends the plain task", () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: paused } };
    const held: PrContext = { ...contextOf(), headSha: "h1", builtAt: T0_MS + 60 * 60_000, failing: [{ name: "lint", state: "FAILURE", link: "l" }] };
    const w = world({ state, context: held });
    wakeWatched(w.deps, "acme/app", 7, rowFor(entry, { ci: "failure" }));
    expect(w.delivered[0]?.prompt).toContain("Failing checks (1): lint.");

    const broken = world({ state });
    broken.deps.context = () => {
      throw new Error("unreadable");
    };

    wakeWatched(broken.deps, "acme/app", 7, rowFor(entry, { ci: "failure" }));
    expect(broken.delivered[0]?.prompt).not.toContain("Bundle read");
  });

  test("a failed wake leaves the triggers unfired, so the tick still sends them", () => {
    const w = world({ state: { version: 1, workspaces: {}, watching: { [key]: entry } }, failDelivery: "no tab" });
    expect(() => wakeWatched(w.deps, "acme/app", 7, rowFor(entry, { ci: "failure" }))).toThrow("no tab");
    expect(w.state().watching?.[key]?.fired).toBeUndefined();
  });

  test("wake refuses an unwatched PR, and a workspace that is busy, iceboxed, departing, a review or on another branch", () => {
    const row = rowFor(entry);

    const live = (over: Partial<WorkspaceState>, agent: AgentState = "done") =>
      world({ state: { version: 1, workspaces: { ws1: workspaceFor(entry, over) }, watching: { [key]: entry } }, agents: { ws1: { state: agent } } });

    expect(() => wakeWatched(world({ state: { version: 1, workspaces: {} } }).deps, "acme/app", 7, row)).toThrow("is not watched");
    expect(() => wakeWatched(live({}, "busy").deps, "acme/app", 7, row)).toThrow("agent is busy");
    expect(() => wakeWatched(live({ iceboxed: { since: T0 } }).deps, "acme/app", 7, row)).toThrow("iceboxed");
    expect(() => wakeWatched(live({ removing: { since: new Date().toISOString() } }).deps, "acme/app", 7, row)).toThrow("being removed");
    // SAFETY: wakeWatched reads only that `review` is set, so the other ReviewEnv fields are left out
    const review = { slug: "acme/app", pr: 7 } as ReviewEnv;
    expect(() => wakeWatched(live({ review }).deps, "acme/app", 7, row)).toThrow("review environment");
    expect(() => wakeWatched(live({ repos: { app: { branch: "other" } } }).deps, "acme/app", 7, row)).toThrow("moved off");
  });
});

describe("freshRows", () => {
  const rows = (n: number): PrRow[] => Array.from({ length: n }, (_, i) => rowFor(entryFor({ pr: i + 1 })));

  test("a young list is complete below the page size; an old or failed one is not used", () => {
    writePrList("prs", { at: T0_MS, rows: rows(2) });
    expect(freshRows(T0_MS + WATCH_ROWS_MAX_AGE_MS, [])?.complete).toBe(true);
    expect(freshRows(T0_MS + WATCH_ROWS_MAX_AGE_MS + 1, [])).toBeUndefined();
    writePrList("prs", { at: T0_MS, rows: rows(MAX_PAGE_SIZE) });
    expect(freshRows(T0_MS, [])?.complete).toBe(false);
    writePrList("prs", { at: T0_MS, rows: [], error: "rate limited" });
    expect(freshRows(T0_MS, [])).toBeUndefined();
  });

  test("covers every owner with no github-orgs, else only those orgs, ignoring case", () => {
    writePrList("prs", { at: T0_MS, rows: [] });
    expect(freshRows(T0_MS, [])?.covers("acme/app")).toBe(true);
    expect(freshRows(T0_MS, ["ACME"])?.covers("acme/app")).toBe(true);
    expect(freshRows(T0_MS, ["other"])?.covers("acme/app")).toBe(false);
  });
});

describe("tick turns", () => {
  test("one sidebar claims each interval", () => {
    expect(claimWatch(T0_MS)).toBe(true);
    expect(claimWatch(T0_MS + WATCH_TICK_MS - 1)).toBe(false);
    expect(claimWatch(T0_MS + WATCH_TICK_MS)).toBe(true);
    expect(readState().watchAt).toBe(T0_MS + WATCH_TICK_MS);
  });

  test("a stamp from a clock that ran ahead expires, so the tick still runs", () => {
    withState((s) => {
      s.watchAt = T0_MS + 9 * 3_600_000;
    });
    expect(claimWatch(T0_MS)).toBe(true);
    expect(readState().watchAt).toBe(T0_MS);
    expect(claimWatch(T0_MS + 1)).toBe(false);
  });

  test("a tick lock held by a live process refuses another; a dead holder's lock is taken", () => {
    withState((s) => {
      s.watchPid = 111;
    });
    expect(takeWatchLock(222, () => true)).toBe(false);
    expect(takeWatchLock(222, () => false)).toBe(true);
    expect(readState().watchPid).toBe(222);
  });
});

describe("watching every PR on the list", () => {
  const entry = entryFor();
  const key = watchKey(entry.slug, entry.pr);
  const empty: State = { version: 1, workspaces: {} };

  test("bot threads and a conflict that predate the watch fire on the first tick, from the list alone", () => {
    const w = world({ state: empty, rows: [rowFor(entry, { botThreads: 2, mergeable: "CONFLICTING", branch: "feat/1-x" })] });
    const report = watchTick(w.deps);
    expect(report.enrolled).toEqual([key]);
    expect(report.fired.map((f) => f.key)).toEqual([key]);
    expect(report.fired[0]?.prompt).toStartWith("/resolve-feedback");
    expect(report.fired[0]?.prompt).toContain("2 unresolved bot review threads");
    expect(w.state().watching?.[key]).toMatchObject({ ws: "watch-app-7", branch: "feat/1-x", listed: true, fired: { threads: "2", conflict: "h1" } });
    expect(watchTick(w.deps).fired).toEqual([]);
  });

  test("a claimed PR whose workspace never finished is watched and woken once its agent rests", () => {
    const state: State = { version: 1, workspaces: { ws1: workspaceFor(entry) } };
    const busy = world({ state, rows: [rowFor(entry, { mergeable: "CONFLICTING" })], agents: { ws1: { state: "busy", atMs: T0_MS } } });
    expect(watchTick(busy.deps).enrolled).toEqual([key]);
    expect(busy.delivered).toEqual([]);
    const idle = world({ state, rows: [rowFor(entry, { mergeable: "CONFLICTING" })], agents: { ws1: { state: "idle", atMs: T0_MS } } });
    expect(watchTick(idle.deps).fired.map((f) => f.prompt)[0]).toStartWith("/merge-main");
    expect(idle.delivered.map((d) => d.ws)).toEqual(["ws1"]);
  });

  test("a listed workspace is not removed as idle, a finished one still is", () => {
    const state: State = { version: 1, workspaces: { ws1: workspaceFor(entry) }, watchSince: T0_MS };
    const agents = { ws1: { state: "idle" as const, atMs: T0_MS } };
    const w = world({ state, rows: [rowFor(entry)], agents });
    expect(watchTick(w.deps).removed).toEqual([]);
    expect(w.state().watching?.[key]?.listed).toBe(true);
    const done = world({ state, rows: [rowFor(entry)], agents: { ws1: { state: "done", atMs: T0_MS + 90 * 60_000, turnStartMs: T0_MS + 60 * 60_000 } } });
    watchTick(done.deps);
    expect(done.state().watching?.[key]?.listed).toBeUndefined();
  });

  test("a blocked PR is watched (silence is not an input: it only mutes badges); paused, opted out, unregistered and branchless ones say why not", () => {
    const rows = [rowFor(entry, { mergeState: "BLOCKED" })];
    expect(watchTick(world({ state: empty, rows: rows.map((r) => ({ ...r, branch: "b" })) }).deps).enrolled).toEqual([key]);
    const paused = world({ state: { ...empty, watching: { [key]: { ...entry, paused: T1 } } }, rows });
    expect(watchTick(paused.deps).notWatched).toEqual([{ key, reason: expect.stringContaining("paused") }]);
    expect(watchTick(world({ state: { ...empty, unwatched: [key] }, rows }).deps).notWatched[0]?.reason).toContain("watch rm");
    expect(watchTick(world({ state: empty, rows, registered: false }).deps).notWatched[0]?.reason).toContain("not registered");
    expect(watchTick(world({ state: empty, rows }).deps).notWatched[0]?.reason).toContain("branch");
  });

  test("an unreadable list is reported, not silent", () => {
    expect(watchTick(world({ state: empty, rows: undefined }).deps).error).toContain("@prs list");
  });

  test("a thread count fires once, again when it changes, and again after all were resolved", () => {
    const e = entryFor();
    const row = rowFor(e, { botThreads: 3 });
    expect(triggersFor(e, row, BOTS).map((t) => t.kind)).toEqual([TriggerKind.Feedback]);
    const fired = markFired(e, triggersFor(e, row, BOTS), T1);
    expect(fired.fired?.threads).toBe("3");
    expect(triggersFor(fired, row, BOTS)).toEqual([]);
    expect(triggersFor(fired, rowFor(e, { botThreads: 4 }), BOTS)).toHaveLength(1);
    const w = world({ state: { version: 1, workspaces: { ws1: workspaceFor(e) }, watching: { [watchKey(e.slug, e.pr)]: fired } }, rows: [rowFor(e)], agents: { ws1: { state: "done", atMs: T0_MS } } });
    watchTick(w.deps);
    expect(w.state().watching?.[watchKey(e.slug, e.pr)]?.fired?.threads).toBeUndefined();
  });
});

describe("watching every PR on the list, holders and respawns", () => {
  const entry = entryFor();
  const key = watchKey(entry.slug, entry.pr);
  const empty: State = { version: 1, workspaces: {} };

  test("a PR another workspace holds through its worktree head or stack is watched under that workspace, not a new one", () => {
    const holder: State = { version: 1, workspaces: { "ENG-2": { created: T0, repos: { app: { branch: "chore/2-older-claim" } } } } };
    const w = world({ state: holder, rows: [rowFor(entry, { mergeable: "CONFLICTING", branch: "feat/1-x" })], holder: "ENG-2", agents: { "ENG-2": { state: "idle", atMs: T0_MS } } });
    const report = watchTick(w.deps);

    expect(report.enrolled).toEqual([key]);
    expect(w.state().watching?.[key]).toMatchObject({ ws: "ENG-2", branch: "feat/1-x" });
    expect(w.delivered.map((d) => d.ws)).toEqual(["ENG-2"]);
    expect(report.dropped).toEqual([]);
  });

  test("an entry whose watch workspace is gone moves to the workspace that now holds its PR, so it is not recreated over and over", () => {
    const failed = { ...entryFor({ ws: "watch-app-7" }), listed: true as const, failure: "claimed by workspace ENG-2", failedAt: T0 };
    const state: State = { version: 1, workspaces: { "ENG-2": { created: T0, repos: { app: { branch: "chore/2-older-claim" } } } }, watching: { [key]: failed } };
    const w = world({ state, rows: [rowFor(failed, { mergeable: "CONFLICTING", branch: "feat/1-x" })], holder: "ENG-2", agents: { "ENG-2": { state: "idle", atMs: T0_MS } } });

    expect(watchTick(w.deps).fired).toEqual([]);
    expect(w.state().watching?.[key]).toMatchObject({ ws: "ENG-2" });
    expect(w.state().watching?.[key]?.failure).toBeUndefined();
    expect(watchTick(w.deps).fired.map((f) => f.key)).toEqual([key]);
    expect(w.delivered.map((d) => d.ws)).toEqual(["ENG-2"]);
  });

  test("holderOf names the workspace whose claim, head or stack covers the branch or PR, and nobody otherwise", () => {
    const state: State = { version: 1, workspaces: { "ENG-2": { created: T0, repos: { app: { branch: "chore/2-older-claim", pr: 3 } } }, other: { created: T0, repos: { lib: { branch: "feat/1-x" } } } } };
    const stacks = [{ trunk: "main", layers: [{ branch: "feat/0-base", pr: 6 }, { branch: "feat/1-x", pr: 7 }] }];
    const head = (heads: Record<string, string>) => (ws: string, c: { branch?: string; pr?: number }) => cover(stacks, [c.branch, heads[ws]], [c.pr]);

    expect(holderOf(state, "app", "feat/1-x", 7, { stacks, coverOf: head({ "ENG-2": "feat/1-x" }) })).toBe("ENG-2");
    expect(holderOf(state, "app", "feat/1-x", 7, { stacks, coverOf: head({ "ENG-2": "feat/0-base" }) })).toBe("ENG-2");
    expect(holderOf(state, "app", "feat/1-x", 7, { stacks, coverOf: head({}) })).toBeUndefined();
  });

  test("a tick recreates at most two workspaces", () => {
    const rows = [1, 2, 3].map((n) => rowFor(entryFor({ pr: n }), { mergeable: "CONFLICTING", branch: `b${n}` }));
    const report = watchTick(world({ state: empty, rows }).deps);
    expect(report.enrolled).toHaveLength(3);
    expect(report.fired).toHaveLength(2);
  });

  test("feedback with no open threads clears the remembered thread count", () => {
    const e = entryFor({ fired: { threads: "3" } });
    expect(markFired(e, [{ kind: TriggerKind.Feedback, key: T1, why: "coderabbitai reviewed or commented" }], T2).fired?.threads).toBeUndefined();
  });

  test("the third PR over the respawn cap fires on the next tick", () => {
    const rows = [1, 2, 3].map((n) => rowFor(entryFor({ pr: n }), { mergeable: "CONFLICTING", branch: `b${n}` }));
    const w = world({ state: empty, rows });
    watchTick(w.deps);
    expect(watchTick(w.deps).fired).toHaveLength(1);
    expect(w.delivered).toHaveLength(3);
  });

  test("a branch held by a workspace with no PR recorded, or one being removed, is not given a second workspace", () => {
    const rows = [rowFor(entry, { mergeable: "CONFLICTING", branch: "feat/1-x" })];
    const noPr: State = { version: 1, workspaces: { ws1: { created: T0, repos: { app: { branch: "feat/1-x" } } } } };
    const a = world({ state: noPr, rows, agents: { ws1: { state: "idle", atMs: T0_MS } } });
    watchTick(a.deps);
    expect(a.state().watching?.[key]?.ws).toBe("ws1");
    const removing: State = { version: 1, workspaces: { ws1: { ...workspaceFor(entry), removing: { since: new Date().toISOString() } } } };
    const b = world({ state: removing, rows, agents: { ws1: { state: "idle", atMs: T0_MS } } });
    watchTick(b.deps);
    expect(b.state().watching?.[key]?.ws).toBe("ws1");
    expect(b.delivered).toEqual([]);
  });

  test("a manual wake keeps the open thread count, so the next tick does not repeat the task", () => {
    const e = entryFor();
    const triggers = manualTriggers(rowFor(e, { botThreads: 2 }));
    expect(markFired(e, triggers, T1).fired?.threads).toBe("2");
    expect(triggersFor(markFired(e, triggers, T1), rowFor(e, { botThreads: 2 }), BOTS)).toEqual([]);
  });
});

describe("a watched PR whose workspace lost its tab", () => {
  const entry = entryFor();
  const key = watchKey(entry.slug, entry.pr);
  const held: State = { version: 1, workspaces: { ws1: workspaceFor(entry) }, watching: { [key]: entry } };

  test("a workspace with no agent pane gets the task even when its last recorded state is busy or unknown", () => {
    const rows = [rowFor(entry, { ci: "failure", botThreads: 1 })];
    const stale = world({ state: held, rows, agents: { ws1: { state: "busy", atMs: T0_MS } }, hasAgentPane: () => false });
    expect(watchTick(stale.deps).fired.map((f) => f.key)).toEqual([key]);
    expect(stale.delivered[0]?.prompt).toStartWith("/resolve-feedback");
    const unknown = world({ state: held, rows, agents: { ws1: { state: undefined } }, hasAgentPane: () => false });
    expect(watchTick(unknown.deps).fired).toHaveLength(1);
    const running = world({ state: held, rows, agents: { ws1: { state: "busy", atMs: T0_MS } }, hasAgentPane: () => true });
    expect(watchTick(running.deps).fired).toEqual([]);
  });

  test("CI that fails again on the same head after a rerun fires again; a steady failure fires once", () => {
    const w = world({ state: held, rows: [rowFor(entry, { ci: "failure" })], agents: { ws1: { state: "done", atMs: T0_MS + 59 * 60_000 } } });
    expect(watchTick(w.deps).fired).toHaveLength(1);
    expect(watchTick(w.deps).fired).toEqual([]);
    const rerun = world({ state: w.state(), rows: [rowFor(entry, { ci: "pending" })], agents: { ws1: { state: "done", atMs: T0_MS + 59 * 60_000 } } });
    watchTick(rerun.deps);
    expect(rerun.state().watching?.[key]?.fired?.ci).toBeUndefined();
    const again = world({ state: rerun.state(), rows: [rowFor(entry, { ci: "failure" })], agents: { ws1: { state: "done", atMs: T0_MS + 59 * 60_000 } } });
    expect(watchTick(again.deps).fired.map((f) => f.prompt)[0]).toContain("CI failed");
    const flap = world({ state: again.state(), rows: [rowFor(entry, { ci: "pending" })], agents: { ws1: { state: "done", atMs: T0_MS + 59 * 60_000 } } });
    watchTick(flap.deps);
    const third = world({ state: flap.state(), rows: [rowFor(entry, { ci: "failure" })], agents: { ws1: { state: "done", atMs: T0_MS + 59 * 60_000 } } });
    expect(watchTick(third.deps).fired).toEqual([]);
  });

  test("a pane the last fire opened counts as starting for a while, so a second task does not chase the first", () => {
    const rows = [rowFor(entry, { mergeable: "CONFLICTING", head: "h2" })];
    const firedAt = new Date(T0_MS + 58 * 60_000).toISOString();
    const recent: State = { ...held, watching: { [key]: { ...entry, firedAt } } };
    const starting = world({ state: recent, rows, agents: { ws1: { state: "busy", atMs: T0_MS } }, hasAgentPane: () => false });
    expect(watchTick(starting.deps).fired).toEqual([]);
    const old: State = { ...held, watching: { [key]: { ...entry, firedAt: T0 } } };
    expect(watchTick(world({ state: old, rows, agents: { ws1: { state: "busy", atMs: T0_MS } }, hasAgentPane: () => false }).deps).fired).toHaveLength(1);
  });

  test("an idle watched workspace with a trigger waiting is sent the task, not removed", () => {
    const idle = { ws1: { state: "done" as const, atMs: T0_MS } };
    const w = world({ state: held, rows: [rowFor(entry, { ci: "failure" })], agents: idle });
    const report = watchTick(w.deps);
    expect(report.removed).toEqual([]);
    expect(w.delivered.map((d) => d.ws)).toEqual(["ws1"]);
    expect(watchTick(world({ state: held, rows: [rowFor(entry)], agents: idle }).deps).removed).toEqual(["ws1"]);
  });

  test("a trigger whose delivery failed does not keep its idle workspace", () => {
    const failing: State = { ...held, watching: { [key]: { ...entry, failure: "no pane", failedAt: T1 } } };
    const w = world({ state: failing, rows: [rowFor(entry, { ci: "failure" })], agents: { ws1: { state: "done", atMs: T0_MS } } });
    expect(watchTick(w.deps).removed).toEqual(["ws1"]);
  });

  test("rearmFired forgets a thread count with no open threads and a CI head that is no longer failing, and keeps the rest", () => {
    const fired = { ci: "h1", threads: "2", conflict: "h1" };
    expect(rearmFired(fired, { ci: "failure", botThreads: 2 })).toBe(fired);
    expect(rearmFired(fired, { ci: "pending", botThreads: 2 })).toEqual({ threads: "2", conflict: "h1", ciRearmed: "h1" });
    expect(rearmFired(fired, { ci: "success", botThreads: 2 })).toEqual({ threads: "2", conflict: "h1", ciRearmed: "h1" });
    expect(rearmFired(fired, { ci: "failure", botThreads: 0 })).toEqual({ ci: "h1", conflict: "h1" });
    expect(rearmFired(fired, { ci: undefined, botThreads: 2 })).toBe(fired);
    expect(rearmFired(fired, { ci: "none", botThreads: 2 })).toBe(fired);
    const once = { ci: "h1", ciRearmed: "h1" };
    expect(rearmFired(once, { ci: "pending" })).toBe(once);
    expect(rearmFired({ ci: "h2", ciRearmed: "h1" }, { ci: "pending" })).toEqual({ ciRearmed: "h2" });
    expect(rearmFired(undefined, { ci: "success" })).toBeUndefined();
  });
});

describe("startup tick", () => {
  test("the startup interval claims a tick the regular one would not", () => {
    // the tick is only started (a detached process) when the claim is taken; the claim itself is what shows here
    const now = Date.now();
    const at = (ms: number) => now - ms;
    expect(WATCH_STARTUP_MS).toBeLessThan(WATCH_TICK_MS);
    withState((s) => {
      s.watchAt = at(WATCH_STARTUP_MS + 1000);
    });
    expect(claimWatch(now, WATCH_TICK_MS)).toBe(false);
    expect(claimWatch(now, WATCH_STARTUP_MS)).toBe(true);
  });
});
