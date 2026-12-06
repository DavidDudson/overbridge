import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  byQueueOrder,
  CheckExit,
  cpuAllows,
  cpuBusyPercent,
  cpuMeter,
  effectiveCpuPercent,
  SKIP_MIN_RUNS,
  exitFor,
  timeoutRefusal,
  Gate,
  gateFor,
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
} from "../src/check-queue";
import { defaultCheckQueue } from "../src/project-config";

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

  test("with nothing running, the first in line starts whatever the load", () => {
    expect(gateFor(me, [me], settings, idle, NOW_MS)).toBe(Gate.Start);
    expect(gateFor(me, [me], settings, { load1: 50, cores: 8 }, NOW_MS)).toBe(Gate.Start);
  });

  test("with nothing running, a ticket still waits for the one ahead of it", () => {
    expect(gateFor(me, [ticket(2, 2), me], settings, { load1: 50, cores: 8 }, NOW_MS)).toBe(Gate.Queue);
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

  test("keeps queue order: waits while a ticket ahead has not started", () => {
    expect(gateFor(me, [settled(1), ticket(2, 2), me], settings, idle, NOW_MS)).toBe(Gate.Queue);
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
