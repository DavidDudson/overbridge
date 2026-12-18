import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { availableParallelism, constants, cpus, loadavg } from "node:os";
import { dirname, join } from "node:path";
import { defaultKey, type QueueOverrides, readOverrides } from "./check-priority";
import { type CheckRecord, classifyCommand, commandGroup, commandLabel, redactCommand, type HistoryStore, historyStore } from "./history";
import { type Estimate, estimateFor, etaSlots, etaSummary, queueEtas, readEstimates, recordRunTime } from "./check-estimate";
import { metaDir } from "./paths";
import { readState } from "./state";
import { CheckResult, checkKey, recordCheckOutcome } from "./progress-facts";
import { createNxScan, daemonOf, isNxCommand, type NxCache, type NxScan } from "./nx-output";
import type { TailBuffer } from "./check-pass";
import { groupAlive, groupCpuSeconds, pidsAlive } from "./proc";
import type { CheckQueue } from "./project-config";
import type { ShellInvocation } from "./shell";
import { addWaits, totalWaitMs, WaitCause, type WaitsMs } from "./wait-cause";
import { exec, isNumber, isRecord, type Json, log } from "./util";

/**
 * `overbridge check`: heavy commands from every workspace, started in queue order while the load leaves room.
 * Each caller drops a ticket in `<meta>/check-queue/`; tickets queue by `queueComparator`. A ticket starts once every
 * live ticket ahead of it that blocks it (`blockersOf`: a light ticket does not wait for a heavy one held by a full heavy slot) is running, fewer than `max-parallel` live tickets of its lane are (a heavy ticket counts every run), and the load allows. Only a ticket's owner writes it, and
 * only the first waiting ticket may start, so the queue needs no lock. Each run has its own process group,
 * which its owner kills on a timeout or a stall.
 */

/** Set in the command's env; a nested `overbridge check` sees it and runs at once instead of queueing behind itself. */
export const HELD_ENV = "OVERBRIDGE_CHECK_HELD";

export const CheckExit = {
  /** No turn, or the load stayed high, within `wait-seconds`. */
  GaveUp: 75,
  TimedOut: 124,
  Stalled: 137,
} as const;

export type CheckExit = (typeof CheckExit)[keyof typeof CheckExit];

export const StopReason = { TimedOut: "timed-out", Stalled: "stalled" } as const;

export type StopReason = (typeof StopReason)[keyof typeof StopReason];

export interface Ticket {
  /** The `overbridge check` process that owns the ticket. */
  pid: number;
  ws: string;
  repo: string;
  command: string;
  queuedAtMs: number;
  /** The workspace's class when it was queued (see `ClassInfo`); a ticket with no `rank` comes from an older overbridge. */
  priority?: string;
  rank?: number;
  icon?: string;
  /** A compile or whole-suite run (`isHeavy`): it counts against `heavy-max-parallel` and runs with the heavy caps. */
  heavy?: boolean;
  /** Group leader of the running command, once it has the turn. */
  runPid?: number;
  runningSinceMs?: number;
  hold?: TicketHold;
}

export interface TicketHold {
  stamp: string;
  passDir: string;
}

export interface RunOptions {
  queuedAtMs?: number;
  hold?: TicketHold;
  stillCurrent?: () => boolean;
}

/** What the watchdog of a running command has seen: why it stopped it, and the last CPU sample. */
export interface RunWatch {
  stopped?: StopReason;
  sample?: CpuSample;
  sampledMs: number;
}

/** The group leader of the command this process is running, so a signal can reach it. */
interface HeldRun {
  runPid?: number;
  startedMs?: number;
  /** A stop signal arrived and `stopRun` is killing the run; it records the run and exits the process. */
  stopping?: NodeJS.Signals;
  /** What held the run back while it queued, so far. */
  waitsMs?: WaitsMs;
  /** The gate interval running since the last poll. */
  open?: { cause: WaitCause; atMs: number };
}

const TURN_POLL_MS = 1_000;

/** Time as `waitForStart` sees it; tests drive it with a fake so the wait-seconds and max-parallel cases never sleep. The kill and stop waits still use real time. */
export interface Clock {
  now(): number;
  sleep(ms: number): Promise<void>;
}

export const realClock: Clock = { now: () => Date.now(), sleep: (ms) => Bun.sleep(ms) };

/** How long the 1-minute load average takes to show most of a new run. */
const LOAD_SETTLE_MS = 60_000;
const MAX_SAMPLE_MS = 15_000;
const DEFAULT_KILL_GRACE_MS = 10_000;

/** Env override for the KILL grace, so a test need not wait the default. Set it for the owner and for `stopChecksFor` alike. */
export const KILL_GRACE_ENV = "OVERBRIDGE_CHECK_KILL_GRACE_MS";

/** How long `killGroup` waits after TERM before KILL: the env's positive integer, else the 10 s default. */
export function killGraceMs(env: NodeJS.ProcessEnv = process.env): number {
  const raw = env[KILL_GRACE_ENV] ?? "";

  return /^[1-9][0-9]*$/.test(raw) ? Number(raw) : DEFAULT_KILL_GRACE_MS;
}

export const queueDir = () => join(metaDir(), "check-queue");

/** Zero-padded so the file names sort in queue order. */
export const ticketName = (t: Pick<Ticket, "queuedAtMs" | "pid">) => `${String(t.queuedAtMs).padStart(15, "0")}-${t.pid}.json`;

export type TicketComparator = (a: Ticket, b: Ticket) => number;

/** Queue order by time alone, as an older overbridge sorts. */
export const byQueueOrder: TicketComparator = (a, b) => a.queuedAtMs - b.queuedAtMs || a.pid - b.pid;

/** A ticket's place in the queue: the check queue view's override, else its class rank and when it was queued. */
export const ticketKey = (t: Ticket, overrides: QueueOverrides = {}) => overrides[ticketName(t)] ?? defaultKey(t.rank ?? 0, t.queuedAtMs);

/** Queue order by class, then time, under the check queue view's overrides. */
export const queueComparator =
  (overrides: QueueOverrides = {}): TicketComparator =>
  (a, b) =>
    ticketKey(a, overrides) - ticketKey(b, overrides) || byQueueOrder(a, b);

/**
 * The comparator every process agrees on for `tickets`. An older overbridge sorts by time only, so while one of its
 * tickets (no `rank`) is queued, every process sorts by time; two orders at once would leave each waiting on the other.
 */
export const comparatorFor = (tickets: readonly Ticket[], overrides: QueueOverrides): TicketComparator =>
  tickets.some((t) => t.rank === undefined) ? byQueueOrder : queueComparator(overrides);

/** The live tickets that sort ahead of `me`. */
const aheadOf = (me: Ticket, live: readonly Ticket[], cmp: TicketComparator): Ticket[] => live.filter((t) => cmp(t, me) < 0);

/** The tickets ahead that `me` waits for: a light ticket skips heavy ones that wait on a full heavy slot, never one that could start, so lights cannot starve it. */
export const blockersOf = (me: Ticket, live: readonly Ticket[], cmp: TicketComparator, slotFull: boolean): Ticket[] =>
  aheadOf(me, live, cmp).filter((t) => me.heavy || !t.heavy || isRunning(t) || !slotFull);

const isRank = (v: Json | undefined) => v === undefined || (Number.isInteger(v) && isNumber(v) && v >= 0);

const isTicket = (v: unknown): v is Ticket => isRecord(v) && Number.isInteger(v.pid) && Number.isFinite(v.queuedAtMs) && isRank(v.rank);

/** Every readable ticket, in queue order. A torn or foreign file is skipped. */
export function readTickets(dir = queueDir(), overrides: QueueOverrides = readOverrides(dir)): Ticket[] {
  const names = (() => {
    try {
      return readdirSync(dir).filter((name) => name.endsWith(".json"));
    } catch {
      return [];
    }
  })();

  const tickets = names
    .flatMap((name) => {
      try {
        const parsed: unknown = JSON.parse(readFileSync(join(dir, name), "utf8"));

        return isTicket(parsed) ? [parsed] : [];
      } catch {
        return [];
      }
    });

  return tickets.toSorted(comparatorFor(tickets, overrides));
}

export interface SplitQueue {
  live: Ticket[];
  dead: Ticket[];
}

/** Tickets whose owner is alive, in queue order, and the ones left by dead owners. */
export function splitQueue(tickets: Ticket[], alive: (pid: number) => boolean): SplitQueue {
  return { live: tickets.filter((t) => alive(t.pid)), dead: tickets.filter((t) => !alive(t.pid)) };
}

/** `splitQueue` with every owner looked up in one batch (`pidsAlive`). */
export function splitLive(tickets: Ticket[]): SplitQueue {
  const alive = pidsAlive(tickets.map((t) => t.pid));

  return splitQueue(tickets, (pid) => alive.has(pid));
}

/** Whether the 1-minute load leaves room to start: under `percent` of `cores`. */
export const loadAllows = (load1: number, cores: number, percent: number) => load1 < (cores * percent) / 100;

/** Whether the measured CPU use, plus the runs it does not show yet, leaves room to start: under `percent` busy. */
export const cpuAllows = (cpuPercent: number | undefined, unsettled: number, cores: number, percent: number) =>
  percent > 100 || (cpuPercent !== undefined && effectiveCpuPercent(cpuPercent, unsettled, cores) < percent);

/** The CPU use the gate compares: what was measured, plus one core per run too new to show in it. */
export const effectiveCpuPercent = (cpuPercent: number, unsettled: number, cores: number) => cpuPercent + (unsettled * 100) / cores;

/** Below this many ms per core, a reading spans a scheduler tick or two and reads as 0% or 100%. */
const MIN_CPU_WINDOW_MS = 500;

/** Every core's idle and total time so far, summed; two of them give the share the CPU was busy in between. */
export interface CpuTimes {
  idleMs: number;
  totalMs: number;
}

export const cpuTimes = (): CpuTimes =>
  cpus().reduce(
    (acc, c) => ({ idleMs: acc.idleMs + c.times.idle, totalMs: acc.totalMs + c.times.user + c.times.nice + c.times.sys + c.times.irq + c.times.idle }),
    { idleMs: 0, totalMs: 0 },
  );

/** How busy every core was, in percent, between two samples; undefined when they span under `minWindowMs` per core. */
export function cpuBusyPercent(prev: CpuTimes, next: CpuTimes, cores: number, minWindowMs = 0): number | undefined {
  const totalMs = next.totalMs - prev.totalMs;

  return totalMs > 0 && totalMs / cores >= minWindowMs ? 100 * (1 - (next.idleMs - prev.idleMs) / totalMs) : undefined;
}

/** A reader of how busy the CPU was since its last reading; it keeps its baseline until a reading spans `minWindowMs`. */
export function cpuMeter(cores: number, sample: () => CpuTimes = cpuTimes, minWindowMs = MIN_CPU_WINDOW_MS): () => number | undefined {
  const baseline = { times: sample() };

  return () => {
    const now = sample();
    const busy = cpuBusyPercent(baseline.times, now, cores, minWindowMs);

    if (busy !== undefined) {
      baseline.times = now;
    }

    return busy;
  };
}

/** When the process group's CPU time last moved. */
export interface CpuSample {
  cpuSeconds: number;
  sinceMs: number;
}

/** Keep the previous sample while the CPU time stands still, so `sinceMs` marks when it stopped moving. */
export const nextSample = (prev: CpuSample | undefined, cpuSeconds: number, nowMs: number): CpuSample =>
  prev && prev.cpuSeconds === cpuSeconds ? prev : { cpuSeconds, sinceMs: nowMs };

export const isStalled = (sample: CpuSample, nowMs: number, stallSeconds: number) => nowMs - sample.sinceMs >= stallSeconds * 1_000;

/** How often the holder samples CPU: often enough to see a stall within a quarter of `stall-seconds`. */
export const sampleIntervalMs = (stallSeconds: number) => Math.min(MAX_SAMPLE_MS, stallSeconds * 250);

export const exitFor = (reason: StopReason): CheckExit => (reason === StopReason.TimedOut ? CheckExit.TimedOut : CheckExit.Stalled);

/** Why `--timeout-seconds` was refused: it may only lower the root config's limit, never raise it. */
export const timeoutRefusal = (requestedSeconds: number | undefined, limitSeconds: number): string | undefined =>
  requestedSeconds !== undefined && requestedSeconds > limitSeconds
    ? `--timeout-seconds ${requestedSeconds} is over the ${limitSeconds}s limit (check-queue.timeout-seconds in the root config.yml); it can only lower it. Split the command into smaller checks instead`
    : undefined;

/** Why a run was stopped at its time limit, and what the agent does next: the limit is fixed, so the work has to shrink. */
/** Whether `ws` is a review environment. A state file that cannot be read counts as one for a workspace named like one, so a check never gets more room than a review may have. */
function tryReview(ws: string): boolean {
  try {
    return readState().workspaces[ws]?.review !== undefined;
  } catch {
    return ws.startsWith("review-");
  }
}

const timedOutMessage = (limitSeconds: number): string =>
  `stopped after ${limitSeconds}s (the time limit; exit 124, NOT a pass and NOT a failure of the code: nothing was verified). This task is too big for one check: split it into smaller ones (one spec file, one project, or an affected-only mode such as \`--changed origin/<base>\`) and run each as its own check. Don't rerun it unchanged. If the command is necessary and slow, the user can give it a longer limit with a check-queue.timeout-rules entry (or heavy-timeout-seconds) in the root config.yml`;

const isRunning = (t: Ticket) => t.runPid !== undefined;

/**
 * The load that runs started in the last minute add but the 1-minute average does not show yet. It counts
 * one core for a run that just started, less as the average catches up, so a burst of starts cannot slip
 * under the load gate together.
 */
export const unsettledLoad = (running: readonly Ticket[], nowMs: number) =>
  running.reduce((sum, t) => sum + Math.exp(-Math.max(0, nowMs - (t.runningSinceMs ?? nowMs)) / LOAD_SETTLE_MS), 0);

export const Gate = {
  Start: "start",
  /** A ticket ahead that blocks this one (`blockersOf`) has not started, so starting now would jump the queue. */
  Queue: "queue",
  /** `max-parallel` runs are already going. */
  Parallel: "parallel",
  /** `heavy-max-parallel` heavy runs are already going. */
  Heavy: "heavy",
  Load: "load",
  /** The CPU is busier than `max-cpu-percent`, or has not been sampled yet. */
  Cpu: "cpu",
} as const;

export type Gate = (typeof Gate)[keyof typeof Gate];

export interface Machine {
  load1: number;
  cores: number;
  /** How busy the CPU was over the last poll; undefined before a second sample. */
  cpuPercent?: number;
}

/** `gateFor` under `overrides`: the queue positions the queue view moved tickets to. */
export const gateWith =
  (overrides: QueueOverrides) =>
  (me: Ticket, live: Ticket[], settings: CheckQueue, machine: Machine, nowMs: number): Gate => {
    if (!blockersOf(me, live, comparatorFor(live, overrides), heavySlotFull(live, settings)).every(isRunning)) {
      return Gate.Queue;
    }

    // a higher class or a moved ticket can sort ahead of runs already going, so the caps count every run
    return capGate(me, live.filter(isRunning), settings, machine, nowMs);
  };

/** Whether `me` may start now, given the live queue, or what holds it back. */
export const gateFor = gateWith({});

function capGate(me: Ticket, running: readonly Ticket[], settings: CheckQueue, machine: Machine, nowMs: number): Gate {
  // `max-parallel` is per lane: heavy runs do not use up a light run's slots, and light runs do not hold a heavy one back
  const inLane = me.heavy ? running : running.filter((t) => !t.heavy);

  if (settings.maxParallel !== undefined && inLane.length >= settings.maxParallel) {
    return Gate.Parallel;
  }

  if (me.heavy && settings.heavyMaxParallel > 0 && running.filter((t) => t.heavy).length >= settings.heavyMaxParallel) {
    return Gate.Heavy;
  }

  // outside load can stay high for hours, so an idle queue always starts one run
  if (running.length === 0) {
    return Gate.Start;
  }

  // the load average counts threads waiting on more than the CPU, so it only backs up the measured CPU use
  const unsettled = unsettledLoad(running, nowMs);

  if (!loadAllows(machine.load1 + unsettled, machine.cores, settings.maxLoadPercent)) {
    return Gate.Load;
  }

  return cpuAllows(machine.cpuPercent, unsettled, machine.cores, settings.maxCpuPercent) ? Gate.Start : Gate.Cpu;
}

/** Passing runs of the exact command a skip needs, so one lucky run cannot send a slow check past the queue. */
export const SKIP_MIN_RUNS = 3;

/**
 * Whether a check this quick starts at once instead of queueing. `estimate` is the exact command's own (`estimateFor`):
 * a command's group mixes in other arguments, so `vitest run` must not borrow the speed of `vitest run a.ts`.
 */
export const skipsQueue = (estimate: Estimate | undefined, settings: Pick<CheckQueue, "skipQueueSeconds">) =>
  estimate !== undefined && estimate.runs >= SKIP_MIN_RUNS && estimate.runMs < settings.skipQueueSeconds * 1_000;

export interface QueueView {
  running: Ticket[];
  waiting: Ticket[];
}

/** The running tickets and the ones waiting, each in queue order, for the sidebar. */
export function queueView(tickets: Ticket[]): QueueView {
  return { running: tickets.filter(isRunning), waiting: tickets.filter((t) => !isRunning(t)) };
}

/** The live queue as the sidebar and the @perf check queue view show it. */
export function readQueue(dir = queueDir(), overrides: QueueOverrides = readOverrides(dir)): QueueView {
  const { live } = splitLive(readTickets(dir, overrides));

  // sorted by the live tickets alone, as `gateFor` sorts, so a dead ticket left by an older build cannot change the order shown
  return queueView(live.toSorted(comparatorFor(live, overrides)));
}

function writeTicket(file: string, ticket: Ticket) {
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(ticket) + "\n");
  renameSync(tmp, file);
}

const signalGroup = (pgid: number, signal: NodeJS.Signals) => {
  try {
    process.kill(-pgid, signal);
  } catch {
    // the group is already gone
  }
};

/** TERM the group so it can clean up, then KILL whatever is left after the grace period. */
async function killGroup(pgid: number) {
  signalGroup(pgid, "SIGTERM");
  const deadline = Date.now() + killGraceMs();

  while (groupAlive(pgid) && Date.now() < deadline) {
    await Bun.sleep(200);
  }

  signalGroup(pgid, "SIGKILL");
}

/** A dead owner's ticket: kill the command it left running, so the queue moves on, then drop the ticket. */
function reap(ticket: Ticket, dir: string) {
  if (ticket.runPid !== undefined && groupAlive(ticket.runPid)) {
    log(`overbridge check: the holder from ${ticket.ws} died; killing what it left running: ${ticket.command}`);
    signalGroup(ticket.runPid, "SIGKILL");
  }

  rmSync(join(dir, ticketName(ticket)), { force: true });
}

/**
 * Stop a queued or running check. Its owner kills the command's group (KILL after the grace period), records the run
 * as killed and drops the ticket; with no owner left, the group is killed and the ticket dropped here.
 */
export function stopTicket(t: Ticket, dir = queueDir()) {
  try {
    process.kill(t.pid, "SIGTERM");

    return;
  } catch {
    // the owner is already gone
  }

  if (t.runPid !== undefined && groupAlive(t.runPid)) {
    signalGroup(t.runPid, "SIGKILL");
  }

  rmSync(join(dir, ticketName(t)), { force: true });
}

/** Time an owner gets to stop its run (`killGroup` ends in KILL) before `stopChecksFor` kills the group itself. */
const stopWaitMs = () => killGraceMs() + 5_000;

/** How long a group gets to die after SIGKILL before `stopChecksFor` gives up. */
const KILL_WAIT_MS = 2_000;

const stopped = (t: Ticket, dir: string) => !existsSync(join(dir, ticketName(t))) && (t.runPid === undefined || !groupAlive(t.runPid));

/**
 * Stop every check `ws` has queued or running (see `stopTicket`) and resolve once each one's command is gone, so a
 * caller can remove the files it was using. Returns how many tickets it stopped.
 */
export async function stopChecksFor(ws: string, dir = queueDir()): Promise<number> {
  const mine = readTickets(dir).filter((t) => t.ws === ws);
  mine.forEach((t) => stopTicket(t, dir));
  const deadline = Date.now() + stopWaitMs();

  while (!mine.every((t) => stopped(t, dir)) && Date.now() < deadline) {
    await Bun.sleep(200);
  }

  const late = mine.filter((t) => !stopped(t, dir));
  late.forEach((t) => {
    if (t.runPid !== undefined) {
      signalGroup(t.runPid, "SIGKILL");
    }

    rmSync(join(dir, ticketName(t)), { force: true });
  });

  const killDeadline = Date.now() + KILL_WAIT_MS;

  while (!late.every((t) => stopped(t, dir)) && Date.now() < killDeadline) {
    await Bun.sleep(100);
  }

  const alive = late.filter((t) => !stopped(t, dir));

  if (alive.length) {
    throw new Error(`could not stop ${alive.map((t) => `${t.repo}: ${t.command} (process group ${t.runPid})`).join("; ")} for ${ws}; kill it, then retry`);
  }

  return mine.length;
}

const NO_VERDICT: ReadonlySet<number> = new Set<number>([CheckExit.GaveUp, CheckExit.TimedOut, CheckExit.Stalled]);

/** Append the run to the workspace's history and record its outcome for the progress bar. Never throws: a check's exit code does not depend on it. */
export interface RecordOptions {
  store?: HistoryStore;
  nx?: NxCache;
  /** What held the run back while it queued. */
  waitsMs?: WaitsMs;
  /** The time limit the run had, in seconds. */
  limitSeconds?: number;
}

export function recordCheck(me: Ticket, startedMs: number, endedMs: number | undefined, exit: number, { store = historyStore(), nx, waitsMs = {}, limitSeconds }: RecordOptions = {}) {
  const end: Pick<CheckRecord, "exit" | "nx" | "limitS"> = { exit };

  if (nx) end.nx = nx;

  if (limitSeconds !== undefined) end.limitS = limitSeconds;
  appendCheck(me, startedMs, endedMs, end, { store, waitsMs });

  // a check that never ran, or that the queue stopped for its time limit or a CPU stall, says nothing about the code
  if (endedMs !== undefined && !NO_VERDICT.has(exit)) {
    recordCheckOutcome(me.ws, checkKey(me.repo, redactCommand(me.command)), exit === 0 ? CheckResult.Passed : CheckResult.Failed, endedMs);
  }
}

/** Append a run someone stopped (`STOP_SIGNALS`), so history does not count it as the command failing. Never throws. */
export function recordKilled(me: Ticket, startedMs: number, endedMs: number | undefined, exit: number, { store = historyStore(), waitsMs = {} }: Omit<RecordOptions, "nx"> = {}) {
  appendCheck(me, startedMs, endedMs, { exit, killed: true }, { store, waitsMs });
}

/** Where a run is appended, and what held it back while it queued. */
interface RecordSink {
  store: HistoryStore;
  waitsMs: WaitsMs;
}

function appendCheck(me: Ticket, startedMs: number, endedMs: number | undefined, end: Pick<CheckRecord, "exit" | "killed" | "nx" | "limitS">, sink: RecordSink) {
  const { store, waitsMs } = sink;

  try {
    const record: CheckRecord = {
      kind: "check",
      at: endedMs ?? startedMs,
      repo: me.repo,
      command: commandLabel(me.command),
      full: redactCommand(me.command),
      group: commandGroup(me.command),
      cls: classifyCommand(me.command),
      queuedMs: startedMs - me.queuedAtMs,
      runMs: endedMs === undefined ? 0 : endedMs - startedMs,
      ...end,
    };

    const accounted = withRemainder(waitsMs, record.queuedMs, me.hold ? WaitCause.Detached : WaitCause.Overhead);

    if (Object.keys(accounted).length) {
      record.waitsMs = accounted;
    }

    if (me.heavy) {
      record.heavy = true;
    }

    store.append(me.ws, record);
  } catch {
    // history is best effort
  }
}

const withRemainder = (waitsMs: WaitsMs, queuedMs: number, cause: WaitCause): WaitsMs => addWaits(waitsMs, { [cause]: Math.max(0, queuedMs - totalWaitMs(waitsMs)) });

const label = (t: Ticket) => `${t.ws}/${t.repo}: ${t.command}`;

/** `; estimated start in ~2m, run ~3m10s` from past runs of the exact same commands, so the agent knows how long it waits. */
function etaLine(me: Ticket, live: Ticket[], settings: CheckQueue, now: number, dir: string): string {
  const store = readEstimates(dirname(dir));
  const queue = queueView(live);

  return etaSummary(queueEtas(queue, store, etaSlots(queue.running.length, settings.maxParallel), now, ticketName).get(ticketName(me)));
}

/** Claude Code's longest Bash tool call: a check still queued past it loses its caller. */
export const BASH_TOOL_TIMEOUT_SECONDS = 600;

/** Room the caller needs after a give-up to read the refusal before its tool call ends. */
const GIVE_UP_MARGIN_SECONDS = 30;

/**
 * The wait an agent's check may take: `wait-seconds`, cut so that the wait, the run (`timeout-seconds`) and the margin fit
 * in one Bash call. A check that gives up in time exits 75 with its reason; one past the call dies with no answer. At least 1.
 */
export const agentWaitSeconds = (s: Pick<CheckQueue, "waitSeconds" | "timeoutSeconds">) =>
  Math.max(1, Math.min(s.waitSeconds, BASH_TOOL_TIMEOUT_SECONDS - s.timeoutSeconds - GIVE_UP_MARGIN_SECONDS));

/** Whether a heavy ticket that has not started is held by `heavy-max-parallel` now. */
export const heavySlotFull = (live: readonly Ticket[], settings: Pick<CheckQueue, "heavyMaxParallel">) =>
  settings.heavyMaxParallel > 0 && live.filter((t) => t.heavy && isRunning(t)).length >= settings.heavyMaxParallel;

/** What held a ticket back at one poll: the gate, with queue order behind a heavy ticket the full heavy slot holds told apart as head-of-line. */
export function waitCauseOf(gate: Exclude<Gate, typeof Gate.Start>, ahead: readonly Ticket[], slotFull: boolean): WaitCause {
  switch (gate) {
    case Gate.Queue:
      return slotFull && ahead.some((t) => t.heavy && !isRunning(t)) ? WaitCause.HeadOfLine : WaitCause.Queue;
    case Gate.Parallel:
      return WaitCause.Parallel;
    case Gate.Heavy:
      return WaitCause.Heavy;
    case Gate.Load:
      return WaitCause.Load;
    case Gate.Cpu:
      return WaitCause.Cpu;
  }
}

export interface WaitOutcome {
  /** False when `deadlineMs` passed first. */
  started: boolean;
  /** The wait split by cause: each poll's gap goes to the cause seen at its start. */
  waitsMs: WaitsMs;
}

/** What `waitForStart` can be given: the clock it waits by, and a call after each poll with the split so far. */
interface WaitHooks {
  clock?: Clock;
  /** Gets the split so far after each poll, so a run stopped while queued can record it. */
  onWait?: (waitsMs: WaitsMs, open?: { cause: WaitCause; atMs: number }) => void;
}

/** One poll's view of the machine and the queue, for what the wait says. */
interface WaitView {
  gate: Exclude<Gate, typeof Gate.Start>;
  settings: CheckQueue;
  live: Ticket[];
  ahead: Ticket[];
  now: number;
  machine: Machine;
}

/** What the queue is running, and how far the machine is over its load or CPU limit. */
interface WaitDescription {
  runningNow: string;
  overMachine: string;
}

function describeWait(v: WaitView): WaitDescription {
  const { settings } = v;
  const { cores, load1, cpuPercent } = v.machine;
  const running = v.live.filter(isRunning);
  const runningNow = running.length ? `running: ${running.map(label).join("; ")}` : "nothing running yet";
  const unsettled = unsettledLoad(running, v.now);

  if (v.gate !== Gate.Cpu) {
    return { runningNow, overMachine: `load ${(load1 + unsettled).toFixed(2)} is over ${((cores * settings.maxLoadPercent) / 100).toFixed(1)} (${settings.maxLoadPercent}% of ${cores} cores)` };
  }

  const busy = cpuPercent === undefined ? "CPU not sampled yet" : `CPU ${Math.round(effectiveCpuPercent(cpuPercent, unsettled, cores))}% busy`;

  return { runningNow, overMachine: `${busy}, max-cpu-percent ${settings.maxCpuPercent}` };
}

const heldByMachine = (gate: Gate): boolean => gate === Gate.Load || gate === Gate.Cpu;

function giveUpLine(v: WaitView): string {
  const d = describeWait(v);

  return heldByMachine(v.gate)
    ? `overbridge check: ${d.overMachine} for ${v.settings.waitSeconds}s (wait-seconds); giving up`
    : `overbridge check: the queue was still busy after ${v.settings.waitSeconds}s (wait-seconds); ${d.runningNow}`;
}

function waitingLine(v: WaitView, eta: string): string {
  const { gate, settings } = v;
  const d = describeWait(v);

  if (heldByMachine(gate)) return `overbridge check: ${d.overMachine}, waiting; ${d.runningNow}${eta}`;
  const cap = gate === Gate.Parallel ? ` (max-parallel ${settings.maxParallel})` : gate === Gate.Heavy ? ` (heavy-max-parallel ${settings.heavyMaxParallel}: another compile is running)` : "";

  return `overbridge check: waiting behind ${v.ahead.length} in the queue${cap}; ${d.runningNow}${eta}`;
}

/** Wait until `me` may start (see `gateFor`). */
export async function waitForStart(me: Ticket, dir: string, settings: CheckQueue, deadlineMs: number, hooks: WaitHooks = {}): Promise<WaitOutcome> {
  const { clock = realClock, onWait = () => {} } = hooks;
  const cores = availableParallelism();
  let announced: string | undefined;
  const readCpu = cpuMeter(cores);
  let waitsMs: WaitsMs = {};
  let last: { cause: WaitCause; atMs: number } | undefined;

  for (;;) {
    const overrides = readOverrides(dir);
    const { live, dead } = splitLive(readTickets(dir, overrides));
    dead.forEach((t) => reap(t, dir));
    const now = clock.now();
    const ahead = blockersOf(me, live, comparatorFor(live, overrides), heavySlotFull(live, settings));
    const machine: Machine = { load1: loadavg()[0] ?? 0, cores, cpuPercent: readCpu() };
    const gate = gateWith(overrides)(me, live, settings, machine, now);

    if (last) {
      waitsMs = addWaits(waitsMs, { [last.cause]: now - last.atMs });
      onWait(waitsMs);
    }

    if (gate === Gate.Start) {
      return { started: true, waitsMs };
    }

    last = { cause: waitCauseOf(gate, ahead, heavySlotFull(live, settings)), atMs: now };
    // the interval now running, so a run stopped mid-poll can still charge it to its cause
    onWait(waitsMs, last);

    const view: WaitView = { gate, settings, live, ahead, now, machine };

    if (now >= deadlineMs) {
      log(giveUpLine(view));

      return { started: false, waitsMs };
    }

    const key = `${gate} ${ahead.map(ticketName).join(" ")}`;

    if (announced !== key) {
      announced = key;
      log(waitingLine(view, etaLine(me, live, settings, now, dir)));
    }

    await clock.sleep(Math.min(TURN_POLL_MS, Math.max(0, deadlineMs - now)));
  }
}

export interface WatchVerdict {
  reason: StopReason;
  message: string;
}

/**
 * One watchdog tick over a running command at `now`: the reason to stop it, if any. Timeout wins over a stall; the CPU is
 * read (`cpuSeconds`) only when a sample is due, and `watch` keeps the last sample between ticks.
 */
export function watchStep(watch: RunWatch, startedMs: number, now: number, settings: Pick<CheckQueue, "timeoutSeconds" | "stallSeconds">, cpuSeconds: () => number): WatchVerdict | undefined {
  if (now - startedMs >= settings.timeoutSeconds * 1_000) {
    return { reason: StopReason.TimedOut, message: timedOutMessage(settings.timeoutSeconds) };
  }

  if (now - watch.sampledMs < sampleIntervalMs(settings.stallSeconds)) {
    return undefined;
  }

  watch.sampledMs = now;
  watch.sample = nextSample(watch.sample, cpuSeconds(), now);

  return isStalled(watch.sample, now, settings.stallSeconds) ? { reason: StopReason.Stalled, message: `killed: it used no CPU for ${settings.stallSeconds}s (stall-seconds)` } : undefined;
}

const signalExitOf = (signal: NodeJS.Signals | number) => (isNumber(signal) ? 128 + signal : signalExit(signal));

const signalExit = (signal: NodeJS.Signals) => 128 + (constants.signals[signal] ?? 0);

/** The signals that stop an `overbridge check` from outside: the check queue view's kill, Ctrl-C, a closed terminal. */
const STOP_SIGNALS: readonly NodeJS.Signals[] = ["SIGINT", "SIGTERM", "SIGHUP"];

/** How a check run ended, from its exit code. */
export const Outcome = { Passed: "passed", Failed: "failed", TimedOut: "timed-out", Stalled: "stalled", GaveUp: "gave-up", Killed: "killed" } as const;

export type Outcome = (typeof Outcome)[keyof typeof Outcome];

export function outcomeOf({ exit, killed }: Pick<CheckRecord, "exit" | "killed">): Outcome {
  if (killed) {
    return Outcome.Killed;
  }

  if (exit === 0) {
    return Outcome.Passed;
  }

  if (exit === CheckExit.GaveUp) {
    return Outcome.GaveUp;
  }

  if (exit === CheckExit.TimedOut) {
    return Outcome.TimedOut;
  }

  if (exit === CheckExit.Stalled) {
    return Outcome.Stalled;
  }

  return Outcome.Failed;
}

/** The variables `checkEnv` sets; `NX_CACHE_DIRECTORY` is left out when the caller already exports one. */
export interface CheckEnv {
  NX_DAEMON?: string;
  NX_PARALLEL?: string;
  NX_CACHE_DIRECTORY?: string;
  NG_BUILD_MAX_WORKERS?: string;
  GOMAXPROCS?: string;
  UV_THREADPOOL_SIZE?: string;
  VITEST_MAX_WORKERS?: string;
  NODE_OPTIONS?: string;
}

/**
 * The environment a check gets before the command's own assignments (which still win): each tool capped at `threads` workers,
 * and one nx cache per repo shared by every workspace but a review one, which builds someone else's code. `threads: 0` adds nothing.
 */
export function checkEnv(settings: Pick<CheckQueue, "threads" | "heavyThreads" | "heavyMemoryMb">, who: { repo: string; ws: string; review: boolean; heavy?: boolean | undefined }, meta: string = metaDir(), env: Record<string, string | undefined> = process.env): CheckEnv {
  const heavyMemory = who.heavy && settings.heavyMemoryMb > 0 && !/--max-old-space-size/.test(env.NODE_OPTIONS ?? "");
  const nodeOptions = heavyMemory ? { NODE_OPTIONS: [env.NODE_OPTIONS, `--max-old-space-size=${settings.heavyMemoryMb}`].filter(Boolean).join(" ") } : {};
  const width = who.heavy && settings.heavyThreads > 0 ? settings.heavyThreads : settings.threads;

  if (width === 0) return nodeOptions;

  const threads = String(width);

  const caps: CheckEnv = {
    // the daemon outlives the run's process group
    NX_DAEMON: "false",
    NX_PARALLEL: threads,
    NG_BUILD_MAX_WORKERS: threads,
    GOMAXPROCS: threads,
    UV_THREADPOOL_SIZE: threads,
    VITEST_MAX_WORKERS: threads,
  };

  if (!env.NX_CACHE_DIRECTORY) caps.NX_CACHE_DIRECTORY = join(meta, "nx-cache", who.repo, ...(who.review ? [who.ws] : []));

  return { ...caps, ...nodeOptions };
}

/** Pass a run's stdout through to ours unchanged while `scan` reads it. Never throws: the scan is best effort. */
export async function teeStdout(stream: ReadableStream<Uint8Array>, scan: Pick<NxScan, "feed" | "drop">, write: (chunk: Uint8Array) => void = (chunk) => void process.stdout.write(chunk)): Promise<void> {
  const decoder = new TextDecoder();

  try {
    for await (const chunk of stream) {
      try {
        write(chunk);
      } catch {
        // our own stdout closed: keep reading so the run is not blocked on a full pipe
      }

      scan.feed(decoder.decode(chunk, { stream: true }));
    }
  } catch {
    // the run's stdout broke mid-read: what was counted is partial, so none of it is recorded
    scan.drop();
  }
}

/** Wait for the tee to drain after the run ended, but not for a grandchild that kept the pipe open. */
const settleTee = async (tee: Promise<void> | undefined): Promise<void> => {
  if (tee) await Promise.race([tee, Bun.sleep(2_000)]);
};

/** What one `runCheck` is running: the command, its ticket and file in the queue `dir`, and where its output tail goes. */
interface Launch {
  inv: ShellInvocation;
  me: Ticket;
  file: string;
  dir: string;
  settings: CheckQueue;
  tail?: TailBuffer | undefined;
}

/** Run the command in its own process group and watch it until it exits, times out or stalls. */
async function runHeld(launch: Launch, caps: CheckEnv, scan: NxScan | undefined, onStart: (pid: number) => void): Promise<number> {
  const { inv, me, file, settings, tail } = launch;
  const env = { ...process.env, ...caps, ...inv.env, [HELD_ENV]: "1" };

  const child = Bun.spawn({
    cmd: inv.cmd,
    cwd: inv.cwd,
    env,
    stdin: "inherit",
    stdout: inv.stdout ? Bun.file(inv.stdout) : scan || tail ? "pipe" : "inherit",
    stderr: tail ? "pipe" : "inherit",
    detached: true,
  });

  onStart(child.pid);
  const startedMs = Date.now();
  writeTicket(file, { ...me, runPid: child.pid, runningSinceMs: startedMs });

  const watch: RunWatch = { sampledMs: startedMs };

  const stop = (reason: StopReason, message: string) => {
    if (watch.stopped) {
      return;
    }

    watch.stopped = reason;
    log(`overbridge check: ${message}: ${me.command}`);
    void killGroup(child.pid);
  };

  const sampleMs = sampleIntervalMs(settings.stallSeconds);

  const timer = setInterval(() => {
    const verdict = watchStep(watch, startedMs, Date.now(), settings, () => groupCpuSeconds(child.pid));

    if (verdict) {
      stop(verdict.reason, verdict.message);
    }
  }, Math.min(1_000, sampleMs));

  // both streams pass through unchanged; the tail keeps what the run said last, for a failure to replay
  const feed = (s: string) => tail?.push(s);
  const out = child.stdout instanceof ReadableStream ? teeStdout(child.stdout, { feed: (s) => (scan?.feed(s), feed(s)), drop: () => scan?.drop() }, tail?.silent ? () => {} : undefined) : undefined;
  const err = tail && child.stderr instanceof ReadableStream ? teeStdout(child.stderr, { feed, drop: () => {} }, (chunk) => void (tail.silent || process.stderr.write(chunk))) : undefined;
  const code = await child.exited;
  clearInterval(timer);
  await settleTee(out);
  await settleTee(err);

  if (watch.stopped) {
    return exitFor(watch.stopped);
  }

  return child.signalCode ? signalExitOf(child.signalCode) : code;
}

/** Wait for the queue and the load, unless a quick check skips them. The exit code to stop with, or undefined to run. */
async function admit(l: Launch, held: HeldRun, o: RunOptions): Promise<number | undefined> {
  const { me, dir, settings } = l;
  const deadlineMs = me.queuedAtMs + settings.waitSeconds * 1_000;

  // a heavy run never skips the queue while heavy-max-parallel is set: a fast history says nothing about this tree
  const quick = skipsQueue(estimateFor(readEstimates(dirname(dir)), me.repo, me.command), settings) && !(me.heavy && settings.heavyMaxParallel > 0);

  if (!quick) {
    const waited = await waitForStart(me, dir, settings, deadlineMs, {
      onWait: (w, open) => {
        held.waitsMs = w;
        held.open = open;
      },
    });

    if (!waited.started) {
      recordCheck(me, Date.now(), undefined, CheckExit.GaveUp, { waitsMs: held.waitsMs });

      return CheckExit.GaveUp;
    }
  }

  if (o.stillCurrent && !o.stillCurrent()) {
    log(`overbridge check: files changed since this check was queued, so it is dropped without running: ${me.command}`);

    return CheckExit.GaveUp;
  }

  return undefined;
}

/** An Nx run's output is read for its cache results, but only when it is not a terminal: a tee would take its colours and live display. */
function nxScanFor(l: Launch, caps: CheckEnv, startedMs: number): NxScan | undefined {
  const { inv, me } = l;
  const reads = isNxCommand(me.command) && !inv.stdout && !process.stdout.isTTY && !process.env.OVERBRIDGE_NO_NX_SCAN;

  return reads ? createNxScan(startedMs, daemonOf(inv.env?.NX_DAEMON ?? caps.NX_DAEMON ?? process.env.NX_DAEMON)) : undefined;
}

/** Run the command and record its outcome. Never returns when a stop signal killed the run: that handler records it and exits. */
async function runAndRecord(l: Launch, held: HeldRun): Promise<number> {
  const { me, dir, settings } = l;
  const startedMs = Date.now();
  const caps = checkEnv(settings, { repo: me.repo, ws: me.ws, review: tryReview(me.ws), heavy: me.heavy });
  const scan = nxScanFor(l, caps, startedMs);

  const code = await runHeld(l, caps, scan, (pid) => {
    held.runPid = pid;
    held.startedMs = startedMs;
  });

  // the run ended because a stop signal killed it; that handler records it and exits
  if (held.stopping) {
    return await new Promise<never>(() => {});
  }

  const endedMs = Date.now();
  recordCheck(me, startedMs, endedMs, code, { nx: scan?.result(), waitsMs: held.waitsMs, limitSeconds: settings.timeoutSeconds });

  // a run that fails fast (a config error, a missing dependency) says nothing about how long a real run takes
  if (code === 0) {
    recordRunTime(dirname(dir), me.repo, me.command, endedMs - startedMs);
  }

  return code;
}

/**
 * Run `inv` when the queue and the load allow, and return its exit code: the command's own, or
 * `CheckExit.GaveUp`, `TimedOut` or `Stalled`. Inside a held run (`HELD_ENV` set) it runs at once.
 */
export async function runCheck(inv: ShellInvocation, who: Pick<Ticket, "ws" | "repo" | "command" | "priority" | "rank" | "icon" | "heavy">, settings: CheckQueue, tail?: TailBuffer, o: RunOptions = {}): Promise<number> {
  if (process.env[HELD_ENV]) {
    return exec(inv.cmd, { cwd: inv.cwd, env: inv.env });
  }

  const dir = queueDir();
  mkdirSync(dir, { recursive: true });
  const me: Ticket = { pid: process.pid, ...who, queuedAtMs: o.queuedAtMs ?? Date.now() };

  if (o.hold) {
    me.hold = o.hold;
  }

  const file = join(dir, ticketName(me));
  writeTicket(file, me);

  const held: HeldRun = {};
  const leave = () => rmSync(file, { force: true });

  /** Keeps the ticket, so the run still counts against `max-parallel`, until the group is gone (`killGroup` ends in KILL). */
  const stopRun = async (signal: NodeJS.Signals): Promise<never> => {
    if (held.runPid !== undefined) {
      await killGroup(held.runPid);
    }

    const now = Date.now();
    // stopped while queued: the poll in progress belongs to its gate cause, not to the remainder
    const waitsMs = held.startedMs === undefined && held.open ? addWaits(held.waitsMs ?? {}, { [held.open.cause]: now - held.open.atMs }) : held.waitsMs;
    recordKilled(me, held.startedMs ?? now, held.startedMs === undefined ? undefined : now, signalExit(signal), { waitsMs });
    leave();
    process.exit(signalExit(signal));
  };

  const onSignal = (signal: NodeJS.Signals) => {
    if (held.stopping) {
      return;
    }

    // set before stopRun: Bun's spawnSync (in groupAlive) runs the event loop, so the run can end inside it
    held.stopping = signal;
    void stopRun(signal);
  };

  STOP_SIGNALS.forEach((s) => process.on(s, onSignal));
  process.on("exit", leave);

  try {
    const launch: Launch = { inv, me, file, dir, settings, tail };
    const refused = await admit(launch, held, o);

    return refused ?? (await runAndRecord(launch, held));
  } finally {
    STOP_SIGNALS.forEach((s) => process.off(s, onSignal));
    process.off("exit", leave);
    leave();
  }
}
