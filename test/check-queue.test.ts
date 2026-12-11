import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  agentWaitSeconds,
  assumeStarts,
  blockersOf,
  byQueueOrder,
  CheckExit,
  type Clock,
  cpuAllows,
  cpuBusyPercent,
  cpuMeter,
  effectiveCpuPercent,
  SKIP_MIN_RUNS,
  exitFor,
  timeoutRefusal,
  Gate,
  gateFor,
  heavySlotFull,
  isStalled,
  KILL_GRACE_ENV,
  killGraceMs,
  loadAllows,
  nextSample,
  queueView,
  readTickets,
  sampleIntervalMs,
  skipsQueue,
  splitLive,
  splitQueue,
  StopReason,
  type Ticket,
  ticketName,
  unsettledLoad,
  waitCauseOf,
  waitForStart,
  watchStep,
  type RunWatch,
  type WatchVerdict,
} from "../src/check-queue";
import { defaultCheckQueue } from "../src/project-config";
import { WaitCause } from "../src/wait-cause";

const ticket = (pid: number, queuedAtMs: number, extra: Partial<Ticket> = {}): Ticket => ({
  pid,
  ws: `w${pid}`,
  repo: "app",
  command: "just test",
  queuedAtMs,
  ...extra,
});

describe("killGraceMs", () => {
  test("defaults to 10 s", () => {
    expect(killGraceMs({})).toBe(10_000);
  });

  test("takes a positive integer from the env", () => {
    expect(killGraceMs({ [KILL_GRACE_ENV]: "1000" })).toBe(1_000);
  });

  test.each(["", "0", "-5", "abc", "1.5", "1e3"])("ignores %p", (value) => {
    expect(killGraceMs({ [KILL_GRACE_ENV]: value })).toBe(10_000);
  });
});

describe("queue order", () => {
  test("ticket names sort the way the queue runs: by time, then pid", () => {
    const tickets = [ticket(9, 1_000), ticket(10, 999), ticket(2, 1_000), ticket(1, 99_999)];
    const byName = tickets.toSorted((a, b) => ticketName(a).localeCompare(ticketName(b)));
    expect(byName).toEqual(tickets.toSorted(byQueueOrder));
    expect(byName.map((t) => t.pid)).toEqual([10, 2, 9, 1]);
  });

  test("dead owners leave the live queue; the rest keep their order", () => {
    const tickets = [ticket(1, 1), ticket(2, 2), ticket(3, 3)];
    const { live, dead } = splitQueue(tickets, (pid) => pid !== 1);
    expect(live.map((t) => t.pid)).toEqual([2, 3]);
    expect(dead.map((t) => t.pid)).toEqual([1]);
  });

  test("splitLive looks every owner up at once: a live process stays, a finished one is dead", async () => {
    const child = Bun.spawn({ cmd: ["true"] });
    await child.exited;
    const { live, dead } = splitLive([ticket(process.pid, 1), ticket(child.pid, 2), ticket(process.pid, 3)]);
    expect(live.map((t) => t.queuedAtMs)).toEqual([1, 3]);
    expect(dead.map((t) => t.pid)).toEqual([child.pid]);
  });
});

describe("readTickets", () => {
  let dir: string;
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "overbridge-queue-"));
  });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  test("reads tickets in queue order and skips torn, foreign and temp files", () => {
    const late = ticket(5, 2_000);
    const early = ticket(7, 1_000, { runPid: 70, runningSinceMs: 1_500 });
    writeFileSync(join(dir, ticketName(late)), JSON.stringify(late));
    writeFileSync(join(dir, ticketName(early)), JSON.stringify(early));
    writeFileSync(join(dir, "torn.json"), '{"pid": 3, "queuedAt');
    writeFileSync(join(dir, "foreign.json"), '{"hello": "there"}');
    writeFileSync(join(dir, `${ticketName(late)}.123.tmp`), JSON.stringify(ticket(4, 1)));
    expect(readTickets(dir)).toEqual([early, late]);
  });

  test("a missing directory is an empty queue", () => {
    expect(readTickets(join(dir, "nope"))).toEqual([]);
  });
});

describe("load gate", () => {
  test("starts only while the load is under the share of the cores", () => {
    expect(loadAllows(5.5, 8, 70)).toBe(true);
    expect(loadAllows(5.6, 8, 70)).toBe(false);
    expect(loadAllows(9, 8, 70)).toBe(false);
    expect(loadAllows(0, 1, 1)).toBe(true);
  });
});

describe("stall tracking", () => {
  test("the sample keeps its start while CPU time stands still and resets when it moves", () => {
    const first = nextSample(undefined, 1.5, 1_000);
    expect(first).toEqual({ cpuSeconds: 1.5, sinceMs: 1_000 });
    const still = nextSample(first, 1.5, 9_000);
    expect(still).toBe(first);
    expect(isStalled(still, 9_000, 8)).toBe(true);
    expect(isStalled(still, 8_999, 8)).toBe(false);
    expect(nextSample(still, 1.6, 10_000)).toEqual({ cpuSeconds: 1.6, sinceMs: 10_000 });
  });

  test("samples a quarter of the stall period apart, at most every 15 s", () => {
    expect(sampleIntervalMs(2)).toBe(500);
    expect(sampleIntervalMs(300)).toBe(15_000);
  });

  test("each stop reason has its own exit code", () => {
    expect(exitFor(StopReason.TimedOut)).toBe(CheckExit.TimedOut);
    expect(exitFor(StopReason.Stalled)).toBe(CheckExit.Stalled);
  });

  test("--timeout-seconds may lower the limit or match it, never raise it", () => {
    expect([undefined, 1, 119, 120].map((s) => timeoutRefusal(s, 120))).toEqual([undefined, undefined, undefined, undefined]);
    expect(timeoutRefusal(121, 120)).toContain("--timeout-seconds 121 is over the 120s limit");
  });
});

describe("start gate", () => {
  const settings = { ...defaultCheckQueue(), maxLoadPercent: 70, maxCpuPercent: 75 };
  const idle = { load1: 0, cores: 8, cpuPercent: 0 };
  const NOW_MS = 10_000_000;
  /** Started long enough ago that the load average shows it. */
  const settled = (pid: number) => ticket(pid, pid, { runPid: pid * 10, runningSinceMs: 0 });
  const me = ticket(5, 5);

  test("a heavy run waits while heavy-max-parallel heavy runs go, and a light one does not", () => {
    const heavy = (pid: number) => ticket(pid, pid, { runPid: pid * 10, runningSinceMs: 0, heavy: true });
    const mine = ticket(5, 5, { heavy: true });
    const wide = { ...settings, maxLoadPercent: 1000, maxCpuPercent: 1000 };
    expect(gateFor(mine, [heavy(1), mine], wide, idle, NOW_MS)).toBe(Gate.Heavy);
    expect(gateFor(mine, [heavy(1), mine], { ...wide, heavyMaxParallel: 2 }, idle, NOW_MS)).toBe(Gate.Start);
    expect(gateFor(mine, [heavy(1), mine], { ...wide, heavyMaxParallel: 0 }, idle, NOW_MS)).toBe(Gate.Start);
    expect(gateFor(me, [heavy(1), me], wide, idle, NOW_MS)).toBe(Gate.Start);
    // a light run going does not count against the heavy cap
    expect(gateFor(mine, [settled(1), mine], wide, idle, NOW_MS)).toBe(Gate.Start);
  });

  describe("lanes", () => {
    const wide = { ...settings, maxLoadPercent: 1000, maxCpuPercent: 1000 };
    const runningHeavy = ticket(1, 1, { runPid: 10, runningSinceMs: 0, heavy: true });
    const waitingHeavy = ticket(2, 2, { heavy: true });

    test("a light run starts past a heavy one that waits for the heavy slot", () => {
      expect(gateFor(me, [runningHeavy, waitingHeavy, me], wide, idle, NOW_MS)).toBe(Gate.Start);
    });

    test("a light run starts beside the ones ahead that start at this poll too, counting them against the caps", () => {
      expect(gateFor(me, [ticket(3, 3), waitingHeavy, me], wide, idle, NOW_MS)).toBe(Gate.Start);
      expect(gateFor(me, [ticket(3, 3), me], { ...wide, maxParallel: 1 }, idle, NOW_MS)).toBe(Gate.Parallel);
      expect(blockersOf(me, [runningHeavy, waitingHeavy, ticket(3, 3), me], byQueueOrder, true).map((t) => t.pid)).toEqual([1, 3]);
    });

    test("a light run starts beside a waiting heavy one only when the heavy one still starts with it, so lights cannot starve it", () => {
      expect(gateFor(me, [waitingHeavy, me], wide, idle, NOW_MS)).toBe(Gate.Start);
      expect(gateFor(me, [waitingHeavy, me], { ...wide, heavyMaxParallel: 0 }, idle, NOW_MS)).toBe(Gate.Start);
      expect(gateFor(me, [waitingHeavy, me], { ...wide, maxParallel: 1 }, idle, NOW_MS)).toBe(Gate.Queue);
    });

    test("a heavy run waits for every ticket ahead, light or heavy", () => {
      const mine = ticket(5, 5, { heavy: true });
      expect(gateFor(mine, [runningHeavy, waitingHeavy, mine], wide, idle, NOW_MS)).toBe(Gate.Queue);
      expect(gateFor(mine, [ticket(3, 3), mine], wide, idle, NOW_MS)).toBe(Gate.Start);
      expect(gateFor(mine, [ticket(3, 3), mine], { ...wide, maxParallel: 1 }, idle, NOW_MS)).toBe(Gate.Parallel);
    });

    test("max-parallel counts per lane for a light run", () => {
      const capped = { ...wide, maxParallel: 1 };
      expect(gateFor(me, [runningHeavy, me], capped, idle, NOW_MS)).toBe(Gate.Start);
      expect(gateFor(me, [settled(3), me], capped, idle, NOW_MS)).toBe(Gate.Parallel);
    });

    test("max-parallel counts every run for a heavy one", () => {
      const capped = { ...wide, maxParallel: 1, heavyMaxParallel: 2 };
      const mine = ticket(5, 5, { heavy: true });
      expect(gateFor(mine, [settled(3), mine], capped, idle, NOW_MS)).toBe(Gate.Parallel);
      expect(gateFor(mine, [runningHeavy, mine], capped, idle, NOW_MS)).toBe(Gate.Parallel);
      expect(gateFor(mine, [mine], capped, idle, NOW_MS)).toBe(Gate.Start);
    });
  });

  test("with nothing running, the first in line starts whatever the load", () => {
    expect(gateFor(me, [me], settings, idle, NOW_MS)).toBe(Gate.Start);
    expect(gateFor(me, [me], settings, { load1: 50, cores: 8 }, NOW_MS)).toBe(Gate.Start);
  });

  test("with nothing running, the one ahead takes the idle start and the load holds the next", () => {
    expect(gateFor(me, [ticket(2, 2), me], settings, { load1: 50, cores: 8 }, NOW_MS)).toBe(Gate.Load);
  });

  test("beside a running check, the load gates the next one", () => {
    expect(gateFor(me, [settled(1), me], settings, { load1: 5.6, cores: 8, cpuPercent: 0 }, NOW_MS)).toBe(Gate.Load);
  });

  test("beside a running check, the measured CPU gates the next one too", () => {
    expect(gateFor(me, [settled(1), me], settings, { load1: 0, cores: 8, cpuPercent: 80 }, NOW_MS)).toBe(Gate.Cpu);
    expect(gateFor(me, [settled(1), me], settings, { load1: 0, cores: 8, cpuPercent: 50 }, NOW_MS)).toBe(Gate.Start);
    expect(gateFor(me, [settled(1), me], settings, { load1: 0, cores: 8 }, NOW_MS)).toBe(Gate.Cpu);
  });

  test("with both over, the load is the reason given", () => {
    expect(gateFor(me, [settled(1), me], settings, { load1: 5.6, cores: 8, cpuPercent: 80 }, NOW_MS)).toBe(Gate.Load);
  });

  test("a run that just started counts toward the CPU gate", () => {
    const fresh = ticket(1, 1, { runPid: 10, runningSinceMs: NOW_MS });
    expect(gateFor(me, [fresh, me], settings, { load1: 0, cores: 8, cpuPercent: 70 }, NOW_MS)).toBe(Gate.Cpu);
    expect(gateFor(me, [settled(1), me], settings, { load1: 0, cores: 8, cpuPercent: 70 }, NOW_MS)).toBe(Gate.Start);
  });

  test("max-cpu-percent over 100 starts before the CPU is sampled", () => {
    expect(gateFor(me, [settled(1), me], { ...settings, maxCpuPercent: 101 }, { load1: 0, cores: 8 }, NOW_MS)).toBe(Gate.Start);
  });

  test("with nothing running, a busy CPU does not hold the first in line", () => {
    expect(gateFor(me, [me], settings, { load1: 0, cores: 8, cpuPercent: 100 }, NOW_MS)).toBe(Gate.Start);
  });

  test("starts beside running tickets, and ignores the tickets behind it", () => {
    expect(gateFor(me, [settled(1), settled(2), me, ticket(6, 6)], settings, idle, NOW_MS)).toBe(Gate.Start);
  });

  test("starts beside a ticket ahead that starts at this poll too, rather than waiting a poll for it", () => {
    expect(gateFor(me, [settled(1), ticket(2, 2), me], settings, idle, NOW_MS)).toBe(Gate.Start);
    expect(assumeStarts(me, [settled(1), ticket(2, 2), me], settings, idle, NOW_MS, byQueueOrder).started.map((t) => t.pid)).toEqual([2]);
  });

  test("behind a ticket the load or CPU holds, the wait is the load or CPU, not the queue", () => {
    expect(gateFor(me, [settled(1), ticket(2, 2), me], settings, { load1: 5.6, cores: 8, cpuPercent: 0 }, NOW_MS)).toBe(Gate.Load);
    expect(gateFor(me, [settled(1), ticket(2, 2), me], settings, { load1: 0, cores: 8, cpuPercent: 80 }, NOW_MS)).toBe(Gate.Cpu);
    expect(assumeStarts(me, [settled(1), ticket(2, 2), me], settings, { load1: 5.6, cores: 8, cpuPercent: 0 }, NOW_MS, byQueueOrder).started).toEqual([]);
  });

  test("keeps queue order behind a ticket held by its own queue", () => {
    const heavyRun = ticket(1, 1, { runPid: 10, runningSinceMs: 0, heavy: true });
    const mine = ticket(5, 5, { heavy: true });
    expect(gateFor(mine, [heavyRun, ticket(2, 2, { heavy: true }), mine], { ...settings, maxLoadPercent: 1000, maxCpuPercent: 1000 }, idle, NOW_MS)).toBe(Gate.Queue);
  });

  test("max-parallel caps the runs; 1 is one at a time", () => {
    const live = [settled(1), settled(2), me];
    expect(gateFor(me, live, { ...settings, maxParallel: 2 }, idle, NOW_MS)).toBe(Gate.Parallel);
    expect(gateFor(me, live, { ...settings, maxParallel: 3 }, idle, NOW_MS)).toBe(Gate.Start);
    expect(gateFor(me, [settled(1), me], { ...settings, maxParallel: 1 }, idle, NOW_MS)).toBe(Gate.Parallel);
  });

  test("a run that just started counts as a core the load average does not show yet", () => {
    const fresh = ticket(1, 1, { runPid: 10, runningSinceMs: NOW_MS });
    expect(unsettledLoad([fresh], NOW_MS)).toBe(1);
    expect(unsettledLoad([fresh], NOW_MS + 60_000)).toBeCloseTo(Math.exp(-1));
    expect(unsettledLoad([settled(1)], NOW_MS)).toBeLessThan(0.001);
    const nearLimit = { load1: 5, cores: 8, cpuPercent: 0 };
    expect(gateFor(me, [fresh, me], settings, nearLimit, NOW_MS)).toBe(Gate.Load);
    expect(gateFor(me, [settled(1), me], settings, nearLimit, NOW_MS)).toBe(Gate.Start);
  });
});

describe("queueView", () => {
  test("empty", () => {
    expect(queueView([])).toEqual({ running: [], waiting: [] });
  });

  test("every started ticket is running; the rest wait", () => {
    const first = ticket(1, 1, { runPid: 11, runningSinceMs: 5 });
    const second = ticket(2, 2, { runPid: 22, runningSinceMs: 6 });
    expect(queueView([first, second, ticket(3, 3)])).toEqual({ running: [first, second], waiting: [ticket(3, 3)] });
  });

  test("a head still waiting for the load counts as waiting", () => {
    expect(queueView([ticket(1, 1), ticket(2, 2)])).toEqual({ running: [], waiting: [ticket(1, 1), ticket(2, 2)] });
  });
});

describe("skipsQueue", () => {
  const settings = { skipQueueSeconds: 10 };

  test("a check whose past runs took under skip-queue-seconds skips the queue", () => {
    expect(skipsQueue({ runMs: 4_000, runs: SKIP_MIN_RUNS }, settings)).toBe(true);
    expect(skipsQueue({ runMs: 10_000, runs: SKIP_MIN_RUNS }, settings)).toBe(false);
  });

  test("too few runs of the exact command queue, however quick", () => {
    expect(skipsQueue({ runMs: 1_000, runs: SKIP_MIN_RUNS - 1 }, settings)).toBe(false);
  });

  test("a check with no past runs queues", () => {
    expect(skipsQueue(undefined, settings)).toBe(false);
  });
});

describe("CPU gate", () => {
  test("busy share between two samples", () => {
    expect(cpuBusyPercent({ idleMs: 100, totalMs: 200 }, { idleMs: 150, totalMs: 400 }, 1)).toBe(75);
    expect(cpuBusyPercent({ idleMs: 100, totalMs: 200 }, { idleMs: 100, totalMs: 200 }, 1)).toBeUndefined();
  });

  test("a reading shorter than the window per core is no reading", () => {
    expect(cpuBusyPercent({ idleMs: 0, totalMs: 0 }, { idleMs: 0, totalMs: 3_900 }, 8, 500)).toBeUndefined();
    expect(cpuBusyPercent({ idleMs: 0, totalMs: 0 }, { idleMs: 1_000, totalMs: 4_000 }, 8, 500)).toBe(75);
  });

  test("the meter keeps its baseline until a reading spans the window", () => {
    const samples = [
      { idleMs: 0, totalMs: 0 },
      { idleMs: 0, totalMs: 100 },
      { idleMs: 500, totalMs: 1_000 },
      { idleMs: 1_500, totalMs: 2_000 },
    ];

    const next = () => samples.shift() ?? { idleMs: 0, totalMs: 0 };
    const read = cpuMeter(1, next, 500);
    expect(read()).toBeUndefined();
    expect(read()).toBe(50);
    expect(read()).toBe(0);
  });

  test("a run that just started counts as one more busy core", () => {
    expect(cpuAllows(70, 0, 8, 75)).toBe(true);
    expect(cpuAllows(70, 1, 8, 75)).toBe(false);
    expect(cpuAllows(undefined, 0, 8, 75)).toBe(false);
    expect(effectiveCpuPercent(70, 1, 8)).toBe(82.5);
  });

  test("over 100 turns the gate off, sampled or not", () => {
    expect(cpuAllows(undefined, 0, 8, 101)).toBe(true);
    expect(cpuAllows(100, 8, 8, 200)).toBe(true);
  });
});

/** Time that moves only when a test sleeps, so waits of seconds take no real time. */
const fakeClock = (startMs = 1_000_000): Clock & { sleeps: number[] } => {
  let t = startMs;
  const sleeps: number[] = [];

  return {
    sleeps,
    now: () => t,
    sleep: async (ms) => {
      sleeps.push(ms);
      t += ms;
    },
  };
};

describe("watchStep (timeout and stall, no real waits)", () => {
  const settings = { timeoutSeconds: 120, stallSeconds: 8 };
  const START = 5_000;
  const watchAt = (): RunWatch => ({ sampledMs: START });

  test("a run past timeout-seconds stops as timed out, exit 124", () => {
    const verdict = watchStep(watchAt(), START, START + 120_000, settings, () => 1);
    expect(verdict?.reason).toBe(StopReason.TimedOut);
    expect(verdict?.message).toContain("120s");
    expect(exitFor(StopReason.TimedOut)).toBe(CheckExit.TimedOut);
  });

  test("before a sample is due it reads no CPU and keeps running", () => {
    const cpu: number[] = [];
    expect(watchStep(watchAt(), START, START + sampleIntervalMs(settings.stallSeconds) - 1, settings, () => cpu.push(1))).toBeUndefined();
    expect(cpu).toEqual([]);
  });

  test("CPU time that stands still for stall-seconds stops it as stalled, exit 137", () => {
    const watch = watchAt();
    const step = sampleIntervalMs(settings.stallSeconds);
    let verdict: WatchVerdict | undefined;
    let now = START;

    for (let i = 0; i < 20 && !verdict; i++) {
      now += step;
      verdict = watchStep(watch, START, now, settings, () => 3);
    }

    expect(verdict?.reason).toBe(StopReason.Stalled);
    expect(verdict?.message).toContain("no CPU for 8s");
    expect(now - START).toBeGreaterThanOrEqual(8_000);
    // the first sample is the baseline, so detection takes stall-seconds plus one sample interval at most
    expect(now - START).toBeLessThanOrEqual(8_000 + step);
    expect(exitFor(StopReason.Stalled)).toBe(CheckExit.Stalled);
  });

  test("CPU that keeps moving never stalls", () => {
    const watch = watchAt();
    let cpu = 0;

    for (let now = START + 2_000; now < START + 100_000; now += 2_000) {
      expect(watchStep(watch, START, now, settings, () => ++cpu)).toBeUndefined();
    }
  });
});

describe("agentWaitSeconds", () => {
  test("cuts the wait so the wait, the run's time limit and the margin fit in a 600 s Bash call", () => {
    expect(agentWaitSeconds({ waitSeconds: 900, timeoutSeconds: 120 })).toBe(450);
    expect(agentWaitSeconds({ waitSeconds: 900, timeoutSeconds: 300 })).toBe(270);
  });

  test("keeps a wait that already fits, and never goes below 1", () => {
    expect(agentWaitSeconds({ waitSeconds: 60, timeoutSeconds: 120 })).toBe(60);
    expect(agentWaitSeconds({ waitSeconds: 900, timeoutSeconds: 600 })).toBe(1);
  });
});

describe("waitCauseOf", () => {
  const waitingHeavy = ticket(1, 0, { heavy: true });
  const runningHeavy = ticket(2, 0, { heavy: true, runPid: 2 });

  test.each([
    [Gate.Queue, [], true, WaitCause.Queue],
    [Gate.Queue, [runningHeavy], true, WaitCause.Queue],
    [Gate.Queue, [ticket(3, 0), waitingHeavy], true, WaitCause.HeadOfLine],
    [Gate.Queue, [ticket(3, 0), waitingHeavy], false, WaitCause.Queue],
    [Gate.Parallel, [waitingHeavy], true, WaitCause.Parallel],
    [Gate.Heavy, [], true, WaitCause.Heavy],
    [Gate.Load, [], false, WaitCause.Load],
    [Gate.Cpu, [], false, WaitCause.Cpu],
  ] as const)("%p with %p ahead and the heavy slot full %p is %p", (gate, ahead, slotFull, cause) => {
    expect(waitCauseOf(gate, ahead, slotFull)).toBe(cause);
  });

  test("the heavy slot is full only with heavy-max-parallel set and that many heavy runs going", () => {
    expect(heavySlotFull([runningHeavy], { heavyMaxParallel: 1 })).toBe(true);
    expect(heavySlotFull([runningHeavy], { heavyMaxParallel: 0 })).toBe(false);
    expect(heavySlotFull([waitingHeavy, ticket(4, 0, { runPid: 4 })], { heavyMaxParallel: 1 })).toBe(false);
  });
});

describe("waitForStart (wait-seconds and max-parallel, fake clock)", () => {
  let dir: string;
  const clock0 = 1_000_000;
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "overbridge-wait-"));
  });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  const put = (t: Ticket) => writeFileSync(join(dir, ticketName(t)), JSON.stringify(t));
  /** Owned by this process, so it counts as live. */
  const holder = () => ticket(process.pid, clock0 - 5_000, { runPid: process.pid, runningSinceMs: clock0 - 5_000 });
  const me = () => ticket(process.pid + 1, clock0);
  const settings = { ...defaultCheckQueue(), maxParallel: 1, maxLoadPercent: 100_000, maxCpuPercent: 100_000, waitSeconds: 5 };

  test("gives up at the deadline while the cap is held, without sleeping past it (exit 75)", async () => {
    const clock = fakeClock(clock0);
    put(holder());
    put(me());
    expect(await waitForStart(me(), dir, settings, clock0 + 5_000, clock)).toEqual({ started: false, waitsMs: { parallel: 5_000 } });
    expect(clock.now()).toBe(clock0 + 5_000);
    expect(clock.sleeps.reduce((a, b) => a + b, 0)).toBe(5_000);
    expect(Math.max(...clock.sleeps)).toBeLessThanOrEqual(1_000);
    expect(CheckExit.GaveUp).toBe(75);
  });

  test("starts at once when a slot is free, with no sleep", async () => {
    const clock = fakeClock(clock0);
    put(me());
    expect(await waitForStart(me(), dir, settings, clock0 + 5_000, clock)).toEqual({ started: true, waitsMs: {} });
    expect(clock.sleeps).toEqual([]);
  });

  test("max-parallel 2 lets a second run start beside one holder", async () => {
    const clock = fakeClock(clock0);
    put(holder());
    put(me());
    expect((await waitForStart(me(), dir, { ...settings, maxParallel: 2 }, clock0 + 5_000, clock)).started).toBe(true);
    expect(clock.sleeps).toEqual([]);
    // the holder was counted as live, not reaped
    expect(existsSync(join(dir, ticketName(holder())))).toBe(true);
  });

  const heavySettings = { ...settings, maxParallel: undefined, heavyMaxParallel: 1 };

  test("a heavy run held by heavy-max-parallel books its wait to the heavy slot", async () => {
    const clock = fakeClock(clock0);
    put({ ...holder(), heavy: true });
    const mine = { ...me(), heavy: true };
    put(mine);
    expect(await waitForStart(mine, dir, heavySettings, clock0 + 5_000, clock)).toEqual({ started: false, waitsMs: { heavy: 5_000 } });
  });

  test("a light run queued behind a waiting heavy one starts at once", async () => {
    const clock = fakeClock(clock0);
    put({ ...holder(), heavy: true });
    put(ticket(process.pid, clock0 - 1_000, { heavy: true }));
    put(me());
    expect(await waitForStart(me(), dir, heavySettings, clock0 + 5_000, clock)).toEqual({ started: true, waitsMs: {} });
    expect(clock.sleeps).toEqual([]);
  });

  test("a heavy run queued behind a waiting heavy one books its wait to head-of-line", async () => {
    const clock = fakeClock(clock0);
    put({ ...holder(), heavy: true });
    put(ticket(process.pid, clock0 - 1_000, { heavy: true }));
    const mine = { ...me(), heavy: true };
    put(mine);
    expect(await waitForStart(mine, dir, heavySettings, clock0 + 5_000, clock)).toEqual({ started: false, waitsMs: { headOfLine: 5_000 } });
  });

  test("a wait that changes cause, then starts, keeps each gap under the cause seen at its start", async () => {
    const heavyHolder = { ...holder(), heavy: true };
    const waitingHeavy = ticket(process.pid, clock0 - 1_000, { heavy: true });
    put(heavyHolder);
    put(waitingHeavy);
    const mine = { ...me(), heavy: true };
    put(mine);
    const base = fakeClock(clock0);
    const seen: object[] = [];

    // after 2 s the heavy run ends and the waiting one starts; 1 s later that one ends too
    const clock: Clock = {
      now: base.now,
      sleep: async (ms) => {
        await base.sleep(ms);

        if (base.now() === clock0 + 2_000) {
          rmSync(join(dir, ticketName(heavyHolder)));
          put({ ...waitingHeavy, runPid: process.pid, runningSinceMs: base.now() });
        }

        if (base.now() === clock0 + 3_000) {
          rmSync(join(dir, ticketName(waitingHeavy)));
        }
      },
    };

    expect(await waitForStart(mine, dir, { ...settings, heavyMaxParallel: 1 }, clock0 + 5_000, clock, (w) => seen.push(w))).toEqual({ started: true, waitsMs: { headOfLine: 2_000, parallel: 1_000 } });
    expect(seen.at(-1)).toEqual({ headOfLine: 2_000, parallel: 1_000 });
  });
});
