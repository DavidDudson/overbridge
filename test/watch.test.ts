import { describe, expect, test } from "bun:test";
import type { AgentState } from "../src/agent-state";
import { defaultWatchConfig, type WatchConfig } from "../src/project-config";
import type { PrRow } from "../src/pr-rows";
import type { State, WatchEntry, WorkspaceState } from "../src/state";
import {
  dormantEntries,
  enrollEntry,
  idleExpired,
  markFired,
  newBotActivity,
  promptFor,
  TriggerKind,
  triggersFor,
  watchedClaim,
  watchedWorkspaces,
  watchKey,
} from "../src/watch";
import { type WatchDeps, watchTick } from "../src/watch-run";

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
    expect(promptFor([ci], url)).toContain("overbridge pr-checks");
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

  test("only a single claimed branch with a PR is watched", () => {
    const entry = entryFor();
    expect(watchedClaim(workspaceFor(entry))).toEqual({ repo: "app", branch: "feat/1-x", pr: 7 });
    expect(watchedClaim({ created: T0, repos: { app: { branch: "b" } } })).toBeUndefined();
    expect(watchedClaim({ created: T0, repos: { app: { branch: "b", pr: 1 }, lib: { branch: "c", pr: 2 } } })).toBeUndefined();
  });

  test("enrolling again keeps the first watch time and never moves the notice back", () => {
    const old = entryFor({ noticedAt: T2 });
    const fresh = { repo: "app", slug: "acme/app", branch: "feat/1-x", pr: 7, ws: "ws1" };
    expect(enrollEntry(old, fresh, T2, T1)).toMatchObject({ since: T0, noticedAt: T2 });
    expect(enrollEntry(undefined, fresh, T2, T1)).toMatchObject({ since: T2, noticedAt: T1 });
  });

  test("a workspace on the watched branch is watching; a gone one is dormant", () => {
    const live = entryFor();
    const gone = entryFor({ ws: "ws2", pr: 8 });
    const moved = entryFor({ ws: "ws3", pr: 9 });

    const state = {
      watching: { a: live, b: gone, c: moved },
      workspaces: { ws1: workspaceFor(live), ws3: { created: T0, repos: { app: { branch: "other" } } } },
    };

    expect([...watchedWorkspaces(state)]).toEqual(["ws1"]);
    expect(dormantEntries(state).map((e) => e.ws)).toEqual(["ws2"]);
  });
});

/** A fake world for one tick: the state lives in memory and every action is recorded. */
function world(opts: { state: State; rows?: PrRow[] | undefined; complete?: boolean; covers?: boolean; agents?: Record<string, { state: AgentState | undefined; atMs?: number }>; clean?: boolean; prsOpen?: boolean; focused?: string; config?: Partial<WatchConfig> }) {
  let state = structuredClone(opts.state);
  const removed: string[] = [];
  const delivered: { ws: string; prompt: string }[] = [];

  const deps: WatchDeps = {
    config: () => ({ ...defaultWatchConfig(), ...opts.config }),
    state: () => state,
    rows: () => (opts.rows ? { rows: opts.rows, complete: opts.complete ?? true, covers: () => opts.covers ?? true } : undefined),
    agent: (ws) => ({ state: opts.agents?.[ws]?.state, atMs: opts.agents?.[ws]?.atMs }),
    clean: () => opts.clean ?? true,
    cache: () => ({ prsOpen: opts.prsOpen ?? true }),
    slug: (repo) => `acme/${repo}`,
    focused: () => opts.focused,
    remove: (ws) => {
      removed.push(ws);

      return undefined;
    },
    deliver: (entry, prompt) => {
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
  };

  return { deps, removed, delivered, state: () => state };
}

describe("watchTick", () => {
  const entry = entryFor();
  const key = watchKey(entry.slug, entry.pr);

  test("a workspace whose agent stopped with its PR open and nothing unsaved is watched from its stop", () => {
    const w = world({ state: { version: 1, workspaces: { ws1: workspaceFor(entry) } }, agents: { ws1: { state: "done", atMs: T0_MS + 60 * 60_000 } } });
    expect(watchTick(w.deps).enrolled).toEqual([key]);
    expect(w.state().watching?.[key]).toMatchObject({ ws: "ws1", branch: "feat/1-x", noticedAt: T1 });
  });

  test("unsaved work, a busy agent or a merged PR is not watched", () => {
    const base = { state: { version: 1 as const, workspaces: { ws1: workspaceFor(entry) } }, agents: { ws1: { state: "done" as const, atMs: T0_MS } } };
    expect(watchTick(world({ ...base, clean: false }).deps).enrolled).toEqual([]);
    expect(watchTick(world({ ...base, agents: { ws1: { state: "busy" } } }).deps).enrolled).toEqual([]);
    expect(watchTick(world({ ...base, prsOpen: false }).deps).enrolled).toEqual([]);
  });

  test("a watched workspace idle past the limit is removed, unless it is in view", () => {
    const state: State = { version: 1, workspaces: { ws1: workspaceFor(entry) }, watching: { [key]: entry } };
    const idle = { ws1: { state: "done" as const, atMs: T0_MS } };
    expect(watchTick(world({ state, agents: idle }).deps).removed).toEqual(["ws1"]);
    expect(watchTick(world({ state, agents: idle, focused: "ws1" }).deps).removed).toEqual([]);
    expect(watchTick(world({ state, agents: { ws1: { state: "done", atMs: T0_MS + 55 * 60_000 } } }).deps).removed).toEqual([]);
  });

  test("a trigger on a removed workspace's PR is marked fired, then delivered", () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: entry } };
    const w = world({ state, rows: [rowFor(entry, { ci: "failure" })] });
    expect(watchTick(w.deps).fired.map((f) => f.outcome)).toEqual(["sent"]);
    expect(w.delivered[0]?.ws).toBe("ws1");
    expect(w.state().watching?.[key]?.fired).toEqual({ ci: "h1" });
    expect(watchTick(w.deps).fired).toEqual([]);
  });

  test("a running or asking agent finishes first; the trigger fires on a later tick", () => {
    const state: State = { version: 1, workspaces: { ws1: workspaceFor(entry) }, watching: { [key]: entry } };
    const w = world({ state, rows: [rowFor(entry, { mergeable: "CONFLICTING" })], agents: { ws1: { state: "waiting" } } });
    expect(watchTick(w.deps).fired).toEqual([]);
    expect(w.state().watching?.[key]?.fired).toBeUndefined();
  });

  test("a PR gone from a complete list is dropped; an incomplete or stale list drops nothing", () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: entry } };
    expect(watchTick(world({ state, rows: [] }).deps).dropped).toEqual([key]);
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
    expect(watchTick(w.deps)).toEqual({ enrolled: [], removed: [], fired: [], dropped: [] });
  });
});
