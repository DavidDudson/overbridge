import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createReaper, GIT_RECHECK_MS, keepTick, type KeepTickDeps, REAP_MARKS_MAX_AGE_MS, type ReapDeps, readReapMarks, writeReapMarks } from "../src/auto-remove";
import type { State, WorkspaceState } from "../src/state";

/** Reaper deps over fixed answers, recording git checks and removals. */
function fake(opts: { ended: string[]; dirty?: string[]; proposals?: Record<string, number> }) {
  const gitChecks: string[] = [];
  const removed: string[] = [];
  const clock = { nowMs: 1_000_000 };
  const dirty = new Set(opts.dirty ?? []);

  const deps: ReapDeps = {
    endedForGood: (ws) => opts.ended.includes(ws),
    gitClean: (ws) => {
      gitChecks.push(ws);

      return !dirty.has(ws);
    },
    remove: (ws) => {
      removed.push(ws);

      return undefined;
    },
    now: () => clock.nowMs,
    openProposals: (ws) => opts.proposals?.[ws] ?? 0,
  };

  return { deps, gitChecks, removed, clock, dirty };
}

describe("createReaper", () => {
  test("keeps an ended workspace whose proposals still wait on the user", () => {
    const f = fake({ ended: ["a", "b"], proposals: { a: 1 } });
    const { unsaved } = createReaper(f.deps)([{ tab: "a" }, { tab: "b" }]);
    expect(f.removed).toEqual(["b"]);
    expect([...unsaved]).toEqual([]);
  });

  test("removes clean ended workspaces and reports dirty ones as unsaved", () => {
    const f = fake({ ended: ["a", "b"], dirty: ["b"] });
    const { unsaved } = createReaper(f.deps)([{ tab: "a" }, { tab: "b" }, { tab: "c" }]);
    expect(f.removed).toEqual(["a"]);
    expect([...unsaved]).toEqual(["b"]);
    expect(f.gitChecks).toEqual(["a", "b"]);
  });

  test("never touches an orchestration tab or a workspace whose removal failed", () => {
    const f = fake({ ended: ["@root", "a"] });
    const { unsaved } = createReaper(f.deps)([{ tab: "@root" }, { tab: "a", error: "pre-remove hook failed" }, { tab: "b", fault: "top cache: got null" }]);
    expect(f.removed).toEqual([]);
    expect(f.gitChecks).toEqual([]);
    expect(unsaved.size).toBe(0);
  });

  test("checks git once per recheck window, then removes once the work is pushed", () => {
    const f = fake({ ended: ["b"], dirty: ["b"] });
    const reap = createReaper(f.deps);
    reap([{ tab: "b" }]);
    f.dirty.delete("b");
    expect([...reap([{ tab: "b" }]).unsaved]).toEqual(["b"]);
    expect(f.gitChecks).toEqual(["b"]);
    f.clock.nowMs += GIT_RECHECK_MS;
    expect(reap([{ tab: "b" }]).unsaved.size).toBe(0);
    expect(f.removed).toEqual(["b"]);
  });
});

describe("one workspace's failure", () => {
  const boom = (bad: string, what: string) => (ws: string) => {
    if (ws === bad) throw new Error(`${what} for ${ws}`);
  };

  test("a git check that throws marks that workspace and the others are still reaped", () => {
    const f = fake({ ended: ["a", "b", "c"], dirty: ["c"] });
    const base = f.deps.gitClean;
    f.deps.gitClean = (ws) => {
      boom("a", "no workspace")(ws);

      return base(ws);
    };

    const { unsaved, faults } = createReaper(f.deps)([{ tab: "a" }, { tab: "b" }, { tab: "c" }]);
    expect(faults.get("a")).toBe("no workspace for a");
    expect(f.removed).toEqual(["b"]);
    expect([...unsaved]).toEqual(["c"]);
  });

  test("an ended check that throws marks that workspace only", () => {
    const f = fake({ ended: ["a", "b"] });
    const base = f.deps.endedForGood;
    f.deps.endedForGood = (ws) => {
      boom("b", "agent file")(ws);

      return base(ws);
    };

    const { faults } = createReaper(f.deps)([{ tab: "a" }, { tab: "b" }]);
    expect([...faults.keys()]).toEqual(["b"]);
    expect(f.removed).toEqual(["a"]);
  });

  test("a removal that throws (a locked state file) marks that workspace, and the others are removed", () => {
    const f = fake({ ended: ["a", "b"] });
    f.deps.remove = (ws) => {
      boom("a", "state is locked")(ws);
      f.removed.push(ws);

      return undefined;
    };

    const { faults } = createReaper(f.deps)([{ tab: "a" }, { tab: "b" }]);
    expect(faults.get("a")).toBe("state is locked for a");
    expect(f.removed).toEqual(["b"]);
  });

  test("a fault is held for the recheck window, then the workspace is tried again", () => {
    const f = fake({ ended: ["a"] });
    let fail = true;
    f.deps.remove = (ws) => {
      if (fail) throw new Error("state is locked");
      f.removed.push(ws);

      return undefined;
    };

    const reap = createReaper(f.deps);
    expect(reap([{ tab: "a" }]).faults.get("a")).toBe("state is locked");
    fail = false;
    expect(reap([{ tab: "a" }]).faults.get("a")).toBe("state is locked");
    expect(f.removed).toEqual([]);
    f.clock.nowMs += GIT_RECHECK_MS;
    expect(reap([{ tab: "a" }]).faults.size).toBe(0);
    expect(f.removed).toEqual(["a"]);
  });

  test("a fault is forgotten once the workspace leaves the list", () => {
    const f = fake({ ended: ["a"] });
    f.deps.remove = () => {
      throw new Error("gone");
    };

    const reap = createReaper(f.deps);
    reap([{ tab: "a" }]);
    expect(reap([]).faults.size).toBe(0);
    f.deps.remove = (ws) => {
      f.removed.push(ws);

      return undefined;
    };

    expect(reap([{ tab: "a" }]).faults.size).toBe(0);
    expect(f.removed).toEqual(["a"]);
  });
});

describe("a card the sidebar could not read", () => {
  test("is never checked or removed, and reports nothing", () => {
    const f = fake({ ended: ["b"] });
    const { unsaved, faults } = createReaper(f.deps)([{ tab: "b", fault: "top cache: got null" }]);
    expect(f.gitChecks).toEqual([]);
    expect(f.removed).toEqual([]);
    expect(faults.size).toBe(0);
    expect(unsaved.size).toBe(0);
  });
});

const live = (over: Partial<WorkspaceState> = {}): WorkspaceState => ({ repos: {}, ...over }) as WorkspaceState;

/** keepTick over fixed state and view, recording what it asked the multiplexer and the reaper to do. */
function tick(over: { workspaces: Record<string, WorkspaceState>; focused?: string; ended?: string[]; order?: string[]; failKeepers?: boolean }) {
  const calls = { orchestration: [] as string[][], agent: [] as string[], reaped: [] as string[][], published: [] as unknown[] };
  const state = { version: 1, workspaces: over.workspaces } as State;

  const deps: KeepTickDeps = {
    state: () => state,
    view: () => ({ order: over.order ?? [], focused: over.focused, atMs: 0 }),
    keepOrchestration: (order) => {
      if (over.failKeepers) throw new Error("tmux gone");
      calls.orchestration.push(order);
    },
    keepAgent: (ws) => {
      if (over.failKeepers) throw new Error("tmux gone");
      calls.agent.push(ws);
    },
    endedForGood: (ws) => (over.ended ?? []).includes(ws),
    cacheFault: () => undefined,
    reap: (candidates) => {
      calls.reaped.push(candidates.map((c) => c.tab));

      return { unsaved: new Set(["w2"]), faults: new Map([["w3", "boom"]]) };
    },
    publish: (r) => calls.published.push(r),
  };

  return { run: () => keepTick(deps), calls };
}

describe("keepTick", () => {
  test("keeps the tabs, Claude in the tab in view, and reaps the live workspaces", () => {
    const f = tick({ workspaces: { w1: live(), w2: live(), gone: live({ iceboxed: { since: "2026-01-01T00:00:00Z" } }) }, focused: "w1", order: ["w1", "w2"] });
    f.run();
    expect(f.calls).toMatchObject({ orchestration: [["w1", "w2"]], agent: ["w1"], reaped: [["w1", "w2"]] });
    expect(f.calls.published).toHaveLength(1);
  });

  test("a keeper that throws does not stop the reaper, and the failure is still reported", () => {
    const f = tick({ workspaces: { w1: live() }, focused: "w1", order: ["w1"], failKeepers: true });

    expect(() => f.run()).toThrow("keep tick: orchestration tabs: tmux gone; agent pane: tmux gone");
    expect(f.calls).toMatchObject({ reaped: [["w1"]] });
    expect(f.calls.published).toHaveLength(1);
  });

  const quiet: [string, Parameters<typeof tick>[0]][] = [
    ["the session ended for good", { workspaces: { w1: live() }, focused: "w1", ended: ["w1"] }],
    ["the tab in view is not a workspace", { workspaces: { w1: live() }, focused: "orchestrator" }],
    ["the multiplexer could not say which tab is in view", { workspaces: { w1: live() } }],
  ];

  test.each(quiet)("does not reopen Claude when %s", (_why, over) => {
    const f = tick(over);
    f.run();
    expect(f.calls.agent).toEqual([]);
  });
});

describe("reap marks", () => {
  const dir = mkdtempSync(join(tmpdir(), "reap-marks-"));
  const marks = { unsaved: new Set(["w2"]), faults: new Map([["w3", "boom"]]) };

  test("two sidebars read the one result the tick published", () => {
    writeReapMarks(dir, marks, 1_000);
    expect(readReapMarks(dir, 1_000 + 10)).toEqual(marks);
    expect(readReapMarks(dir, 1_000 + 20)).toEqual(marks);
  });

  test("marks older than the limit, or unreadable, show nothing", () => {
    writeReapMarks(dir, marks, 1_000);
    expect(readReapMarks(dir, 1_000 + REAP_MARKS_MAX_AGE_MS + 1)).toEqual({ unsaved: new Set(), faults: new Map() });
    writeFileSync(join(dir, "reap.json"), "{nope");
    expect(readReapMarks(dir, 1_000)).toEqual({ unsaved: new Set(), faults: new Map() });
    rmSync(dir, { recursive: true, force: true });
    expect(readReapMarks(dir, 1_000)).toEqual({ unsaved: new Set(), faults: new Map() });
  });
});
