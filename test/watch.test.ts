import { describe, expect, test } from "bun:test";
import type { AgentState } from "../src/agent-state";
import type { PrRow } from "../src/pr-rows";
import type { ReviewEnv, State, WatchEntry, WorkspaceState } from "../src/state";
import { manualTriggers, promptFor, TriggerKind, PUSH_AND_STOP, watchKey, watchMarks, WatchMark } from "../src/watch";
import { openPrRow, takeWatchLock, wakeWatched, type WakeDeps } from "../src/watch-run";
import { readState, withState } from "../src/state";
import { CONTEXT_VERSION, type PrContext } from "../src/pr-context";

const T0 = "2026-12-01T00:00:00.000Z";
const T1 = "2026-12-01T01:00:00.000Z";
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

/** A fake world for one wake: the state lives in memory and every delivery is recorded. */
function world(opts: { state: State; agents?: Record<string, { state: AgentState | undefined }>; failDelivery?: string; context?: PrContext }) {
  let state = structuredClone(opts.state);
  const delivered: { ws: string; prompt: string }[] = [];

  const deps: WakeDeps = {
    state: () => state,
    agent: (ws) => ({ state: opts.agents?.[ws]?.state }),
    context: (slug, pr) => (opts.context && opts.context.slug === slug && opts.context.pr === pr ? { bundle: opts.context, file: "/meta/pr-context/acme-app-7.json" } : undefined),
    deliver: async (entry, prompt) => {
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
  };

  return { deps, delivered, state: () => state };
}

describe("task prompts", () => {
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

describe("watch marks and manual triggers", () => {
  const entry = entryFor();
  const key = watchKey(entry.slug, entry.pr);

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

  test("wake delivers now, even while paused, and marks the triggers fired so the tick does not repeat them", async () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: paused } };
    const w = world({ state });
    expect(await wakeWatched(w.deps, "acme/app", 7, rowFor(entry, { ci: "failure" }))).toBe(`${key}: sent`);
    expect(w.delivered[0]?.ws).toBe("ws1");
    expect(w.state().watching?.[key]).toMatchObject({ fired: { ci: "h1" }, firedFor: "CI failed", paused: T0 });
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

  test("a wake carries the digest too, and a bundle read that throws sends the plain task", async () => {
    const state: State = { version: 1, workspaces: {}, watching: { [key]: paused } };
    const held: PrContext = { ...contextOf(), headSha: "h1", builtAt: T0_MS + 60 * 60_000, failing: [{ name: "lint", state: "FAILURE", link: "l" }] };
    const w = world({ state, context: held });
    await wakeWatched(w.deps, "acme/app", 7, rowFor(entry, { ci: "failure" }));
    expect(w.delivered[0]?.prompt).toContain("Failing checks (1): lint.");

    const broken = world({ state });
    broken.deps.context = () => {
      throw new Error("unreadable");
    };

    await wakeWatched(broken.deps, "acme/app", 7, rowFor(entry, { ci: "failure" }));
    expect(broken.delivered[0]?.prompt).not.toContain("Bundle read");
  });

  test("a failed wake leaves the triggers unfired, so the tick still sends them", async () => {
    const w = world({ state: { version: 1, workspaces: {}, watching: { [key]: entry } }, failDelivery: "no tab" });
    await expect(wakeWatched(w.deps, "acme/app", 7, rowFor(entry, { ci: "failure" }))).rejects.toThrow("no tab");
    expect(w.state().watching?.[key]?.fired).toBeUndefined();
  });

  test("wake refuses an unwatched PR, and a workspace that is busy, iceboxed, departing, a review or on another branch", async () => {
    const row = rowFor(entry);

    const live = (over: Partial<WorkspaceState>, agent: AgentState = "done") =>
      world({ state: { version: 1, workspaces: { ws1: workspaceFor(entry, over) }, watching: { [key]: entry } }, agents: { ws1: { state: agent } } });

    await expect(wakeWatched(world({ state: { version: 1, workspaces: {} } }).deps, "acme/app", 7, row)).rejects.toThrow("is not watched");
    await expect(wakeWatched(live({}, "busy").deps, "acme/app", 7, row)).rejects.toThrow("agent is busy");
    await expect(wakeWatched(live({ iceboxed: { since: T0 } }).deps, "acme/app", 7, row)).rejects.toThrow("iceboxed");
    await expect(wakeWatched(live({ removing: { since: new Date().toISOString() } }).deps, "acme/app", 7, row)).rejects.toThrow("being removed");
    // SAFETY: wakeWatched reads only that `review` is set, so the other ReviewEnv fields are left out
    const review = { slug: "acme/app", pr: 7 } as ReviewEnv;
    await expect(wakeWatched(live({ review }).deps, "acme/app", 7, row)).rejects.toThrow("review environment");
    await expect(wakeWatched(live({ repos: { app: { branch: "other" } } }).deps, "acme/app", 7, row)).rejects.toThrow("moved off");
  });
});

describe("tick turns", () => {
  test("a tick lock held by a live process refuses another; a dead holder's lock is taken", () => {
    withState((s) => {
      s.watchPid = 111;
    });
    expect(takeWatchLock(222, () => true)).toBe(false);
    expect(takeWatchLock(222, () => false)).toBe(true);
    expect(readState().watchPid).toBe(222);
  });
});
