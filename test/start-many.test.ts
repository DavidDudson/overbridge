import { describe, expect, test } from "bun:test";
import { emptyPressureState, writePressureState } from "../src/pressure-state";
import { calmPressure, pressureFromState, capFor, failureDetail, type ManyDeps, type Outcome, OutcomeStatus, parseIds, type PressureView, renderOutcomes, type StartResult, startMany } from "../src/start-many";

const ok = (ws: string): StartResult => ({ code: 0, stdout: `${ws}\n`, stderr: "" });

interface Log {
  started: string[];
  maxInFlight: number;
  inFlight: number;
  removed: string[];
  sleeps: number;
}

/** Fake deps: starts finish when `release(id)` is called, a fake clock moves only on sleep. */
function harness(o: { pressure?: () => PressureView; results?: Record<string, StartResult>; existing?: string[]; created?: Record<string, string> } = {}) {
  let t = 0;
  const live = new Set(o.existing ?? []);
  const pending = new Map<string, () => void>();
  const log: Log = { started: [], maxInFlight: 0, inFlight: 0, removed: [], sleeps: 0 };

  const deps: ManyDeps = {
    startOne: (id) =>
      new Promise((resolve) => {
        log.started.push(id);
        log.inFlight++;
        log.maxInFlight = Math.max(log.maxInFlight, log.inFlight);
        pending.set(id, () => {
          log.inFlight--;
          const made = o.created?.[id];

          if (made) live.add(made);
          resolve(o.results?.[id] ?? ok(`ws-${id}`));
        });
      }),
    pressure: o.pressure ?? calmPressure,
    nameOf: (id) => `ws-${id}`,
    workspaces: () => live,
    remove: (n) => {
      live.delete(n);
      log.removed.push(n);
    },
    sleep: async (ms) => {
      log.sleeps++;
      t += ms;
      // a macrotask, so a loop that only sleeps cannot starve the test's own timers
      await new Promise((r) => setTimeout(r, 0));
    },
    now: () => t,
  };

  const release = async (...ids: string[]) => {
    for (const id of ids) pending.get(id)!();
    await new Promise((r) => setTimeout(r, 0));
  };

  return { deps, log, release, pending };
}

const settle = () => new Promise((r) => setTimeout(r, 0));

describe("capFor", () => {
  test("calm gives the max, hot one, a stopped or killed machine none", () => {
    expect(capFor(4, calmPressure())).toBe(4);
    expect(capFor(4, { level: 0, hot: 2, asleep: 0 })).toBe(1);
    expect(capFor(4, { level: 1, hot: 0, asleep: 0 })).toBe(1);
    expect(capFor(4, { level: 2, hot: 0, asleep: 0 })).toBe(0);
    expect(capFor(4, { level: 0, hot: 0, asleep: 1 })).toBe(0);
    expect(capFor(4, { level: 3, hot: 0, asleep: 0 })).toBe(0);
    expect(capFor(1, { level: 0, hot: 2, asleep: 0 })).toBe(1);
  });
});

describe("startMany", () => {
  test("never runs more than the cap at once, and starts all", async () => {
    const h = harness();
    const done = startMany(["1", "2", "3", "4", "5"], h.deps, { max: 2, waitMs: 1000 });
    await settle();
    expect(h.log.started).toEqual(["1", "2"]);
    await h.release("1");
    await settle();
    expect(h.log.started).toEqual(["1", "2", "3"]);
    await h.release("2", "3");
    await settle();
    await h.release("4", "5");
    const rows = await done;
    expect(h.log.maxInFlight).toBe(2);
    expect(rows.map((r) => r.status)).toEqual(Array(5).fill(OutcomeStatus.Started));
    expect(rows[0]!.workspace).toBe("ws-1");
  });

  test("a hot machine drops the cap to one for the rest", async () => {
    let hot = false;
    const h = harness({ pressure: () => (hot ? { level: 0, hot: 3, asleep: 0 } : calmPressure()) });
    const done = startMany(["1", "2", "3", "4"], h.deps, { max: 3, waitMs: 1000 });
    await settle();
    expect(h.log.started).toEqual(["1", "2", "3"]);
    hot = true;
    await h.release("1");
    await settle();
    // two still running, over the hot cap of one, so 4 waits
    expect(h.log.started).toEqual(["1", "2", "3"]);
    await h.release("2", "3");
    await settle();
    expect(h.log.started).toEqual(["1", "2", "3", "4"]);
    await h.release("4");
    expect((await done).every((r) => r.status === OutcomeStatus.Started)).toBe(true);
  });

  test("launches are at least the stagger apart, and the first one waits for nothing", async () => {
    const h = harness();
    const stamps: number[] = [];
    const startOne = h.deps.startOne;
    h.deps.startOne = (id) => {
      stamps.push(h.deps.now());

      return startOne(id);
    };

    const done = startMany(["1", "2", "3"], h.deps, { max: 3, waitMs: 1000, pollMs: 1000, staggerMs: 2500 });

    for (let i = 0; i < 10; i++) await settle();

    await h.release("1", "2", "3");
    const rows = await done;
    expect(rows.every((r) => r.status === OutcomeStatus.Started)).toBe(true);
    expect(stamps[0]).toBe(0);
    expect(stamps[1]! - stamps[0]!).toBeGreaterThanOrEqual(2500);
    expect(stamps[2]! - stamps[1]!).toBeGreaterThanOrEqual(2500);
  });

  test("the stagger is not a pressure wait: a long gap never skips the rest", async () => {
    const h = harness();
    const stamps: number[] = [];
    const startOne = h.deps.startOne;
    h.deps.startOne = (id) => {
      stamps.push(h.deps.now());

      return startOne(id);
    };

    const done = startMany(["1", "2"], h.deps, { max: 2, waitMs: 1000, pollMs: 1000, staggerMs: 30_000 });

    for (let i = 0; i < 40; i++) await settle();
    await h.release("1", "2");
    expect((await done).map((r) => r.status)).toEqual([OutcomeStatus.Started, OutcomeStatus.Started]);
    expect(stamps[1]! - stamps[0]!).toBeGreaterThanOrEqual(30_000);
  });

  test("a stagger of 0 launches back to back", async () => {
    const h = harness();
    const done = startMany(["1", "2", "3"], h.deps, { max: 3, waitMs: 1000, staggerMs: 0 });
    await settle();
    expect(h.log.started).toEqual(["1", "2", "3"]);
    expect(h.log.sleeps).toBe(0);
    await h.release("1", "2", "3");
    await done;
  });

});

describe("startMany queue and pressure", () => {
  test("a deep check queue holds the next launch until it drains, never the first", async () => {
    let waiting = 9;
    const h = harness();
    h.deps.queueWaiting = () => waiting;
    const done = startMany(["1", "2"], h.deps, { max: 2, waitMs: 60_000, pollMs: 1000, maxQueueWaiting: 6 });
    await settle();
    expect(h.log.started).toEqual(["1"]);
    waiting = 6;
    await settle();
    expect(h.log.started).toEqual(["1", "2"]);
    await h.release("1", "2");
    await done;
  });

  test("a queue that stays deep delays the batch by waitMs, then it launches anyway", async () => {
    const h = harness();
    h.deps.queueWaiting = () => 99;
    const done = startMany(["1", "2"], h.deps, { max: 2, waitMs: 3000, pollMs: 1000, maxQueueWaiting: 6 });

    // each hold sleeps one macrotask on the fake clock
    for (let i = 0; i < 10; i++) await settle();

    expect(h.log.started).toEqual(["1", "2"]);
    expect(h.log.sleeps).toBeGreaterThanOrEqual(3);
    await h.release("1", "2");
    const rows = await done;
    expect(rows.map((r) => r.status)).toEqual([OutcomeStatus.Started, OutcomeStatus.Started]);
  });

  test("a stopped machine holds the rest, then skips them after the wait", async () => {
    let stopped = false;
    const h = harness({ pressure: () => (stopped ? { level: 2, hot: 0, asleep: 1 } : calmPressure()) });
    const done = startMany(["1", "2", "3"], h.deps, { max: 1, waitMs: 5000, pollMs: 1000 });
    await settle();
    stopped = true;
    await h.release("1");
    const rows = await done;
    expect(rows.map((r) => r.status)).toEqual([OutcomeStatus.Started, OutcomeStatus.Skipped, OutcomeStatus.Skipped]);
    expect(rows[1]!.detail).toContain("pressure");
    expect(h.log.started).toEqual(["1"]);
    expect(h.log.sleeps).toBeGreaterThanOrEqual(5);
  });

  test("pressure that clears inside the wait resumes the queue", async () => {
    let stopped = true;
    const h = harness({ pressure: () => (stopped ? { level: 2, hot: 0, asleep: 1 } : calmPressure()) });
    const done = startMany(["1"], h.deps, { max: 1, waitMs: 60_000, pollMs: 1000 });
    await settle();
    expect(h.log.started).toEqual([]);
    stopped = false;
    await settle();
    await h.release("1");
    expect((await done)[0]!.status).toBe(OutcomeStatus.Started);
  });

});

describe("startMany failures and cleanup", () => {
  test("a refusal in the middle fails only that item and names the claim", async () => {
    const refused: StartResult = { code: 1, stdout: "", stderr: "overbridge: app 7-feat-x (or its stack or issue) is claimed by workspace gh-app-7\n   at checkout (commands.ts:378)" };
    const h = harness({ results: { "2": refused } });
    const done = startMany(["1", "2", "3"], h.deps, { max: 3, waitMs: 1000 });
    await settle();
    await h.release("1", "2", "3");
    const rows = await done;
    expect(rows.map((r) => r.status)).toEqual([OutcomeStatus.Started, OutcomeStatus.Failed, OutcomeStatus.Started]);
    expect(rows[1]!.detail).toBe("app 7-feat-x (or its stack or issue) is claimed by workspace gh-app-7");
    expect(h.log.removed).toEqual([]);
  });

  test("cleanup removes a workspace a failed start left behind, never one that existed", async () => {
    const dead: StartResult = { code: 137, stdout: "", stderr: "" };
    const h = harness({ results: { "1": dead, "2": dead }, existing: ["ws-2"], created: { "1": "ws-1" } });
    const done = startMany(["1", "2"], h.deps, { max: 2, waitMs: 1000 });
    await settle();
    await h.release("1", "2");
    const rows = await done;
    expect(h.log.removed).toEqual(["ws-1"]);
    expect(rows[0]!.cleaned).toBe("ws-1");
    expect(rows[1]!.cleaned).toBeUndefined();
    expect(rows[1]!.detail).toBe("exit 137");
  });

  test("a start that throws is a failure, not a crash", async () => {
    const h = harness();
    h.deps.startOne = () => Promise.reject(new Error("spawn ENOENT"));
    const rows = await startMany(["1"], h.deps, { max: 1, waitMs: 0 });
    expect(rows[0]).toMatchObject({ status: OutcomeStatus.Failed, detail: "spawn ENOENT" });
  });

  test("an unknown workspace name skips cleanup", async () => {
    const h = harness({ results: { "1": { code: 1, stdout: "", stderr: "boom" } }, created: { "1": "ws-1" } });
    h.deps.nameOf = () => undefined;
    const done = startMany(["1"], h.deps, { max: 1, waitMs: 0 });
    await settle();
    await h.release("1");
    const [row] = await done;
    expect(h.log.removed).toEqual([]);
    expect(row!.cleaned).toBeUndefined();
  });

  test("a throw while settling fails that row and keeps the others", async () => {
    const h = harness({ results: { "1": { code: 1, stdout: "", stderr: "boom" } } });
    let reads = 0;
    h.deps.workspaces = () => {
      if (reads++ > 0) throw new Error("state unreadable");

      return new Set();
    };

    const done = startMany(["1", "2"], h.deps, { max: 2, waitMs: 0 });
    await settle();
    await h.release("1", "2");
    const rows = await done;
    expect(rows[0]).toMatchObject({ status: OutcomeStatus.Failed, detail: "state unreadable" });
    expect(rows[1]!.status).toBe(OutcomeStatus.Started);
  });

  test("a failed cleanup is reported on the row", async () => {
    const h = harness({ results: { "1": { code: 1, stdout: "", stderr: "boom" } }, created: { "1": "ws-1" } });
    h.deps.remove = () => {
      throw new Error("locked");
    };

    const done = startMany(["1"], h.deps, { max: 1, waitMs: 0 });
    await settle();
    await h.release("1");
    const [row] = await done;
    expect(row!.detail).toBe("boom; could not remove half-made ws-1: locked");
  });
});

describe("pressureFromState", () => {
  test("a missing file is calm, a written one maps to the view", () => {
    expect(pressureFromState()).toEqual(calmPressure());
    writePressureState({ ...emptyPressureState(), level: 2, hot: 4, asleep: [{ ws: "a", pids: [2], label: "x", since: 1 }] });
    expect(pressureFromState()).toEqual({ level: 2, hot: 4, asleep: 1 });
    writePressureState(emptyPressureState());
  });
});

describe("helpers", () => {
  test("parseIds refuses none and duplicates", () => {
    expect(() => parseIds([])).toThrow("at least one");
    expect(() => parseIds(["1", "2", "1"])).toThrow("1 is listed twice");
    expect(parseIds(["1", "2"])).toEqual(["1", "2"]);
  });

  test("failureDetail falls back to the last line, then the exit code", () => {
    expect(failureDetail({ code: 1, stdout: "", stderr: "a\nb" })).toBe("b");
    expect(failureDetail({ code: 3, stdout: "", stderr: "" })).toBe("exit 3");
  });

  test("renderOutcomes is one table with a summary", () => {
    const rows: Outcome[] = [
      { id: "1", status: OutcomeStatus.Started, workspace: "gh-app-1" },
      { id: "22", status: OutcomeStatus.Failed, detail: "claimed by workspace x", cleaned: "gh-app-22" },
      { id: "3", status: OutcomeStatus.Skipped, detail: "machine under pressure; not started" },
    ];

    expect(renderOutcomes(rows)).toBe(
      ["1   started gh-app-1", "22  failed: claimed by workspace x (removed half-made gh-app-22)", "3   skipped: machine under pressure; not started", "1 started, 1 failed, 1 skipped"].join("\n"),
    );
  });
});
