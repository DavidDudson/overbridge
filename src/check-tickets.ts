import { existsSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { defaultKey, type QueueOverrides, readOverrides } from "./check-priority";
import type { CheckRecord } from "./history";
import { metaDir } from "./paths";
import { groupAlive, pidsAlive } from "./proc";
import { isNumber, isRecord, type Json } from "./util";

/** Set in the command's env; a nested `overbridge check` sees it and runs at once instead of queueing behind itself. */
export const HELD_ENV = "OVERBRIDGE_CHECK_HELD";

export const CheckExit = {
  /** No turn, or the load stayed high, within `wait-seconds`. */
  GaveUp: 75,
  TimedOut: 124,
  Stalled: 137,
} as const;

export type CheckExit = (typeof CheckExit)[keyof typeof CheckExit];

export interface Ticket {
  /** The `overbridge check` process that owns the ticket. */
  pid: number;
  ws: string;
  repo: string;
  command: string;
  queuedAtMs: number;
  /** The workspace's class when it was queued; a ticket with no `rank` comes from an older overbridge. */
  priority?: string;
  rank?: number;
  icon?: string;
  /** A compile or whole-suite run: it counts against `heavy-max-parallel` and runs with the heavy caps. */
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

/** Time as the wake and hold code sees it; tests drive it with a fake so nothing sleeps. */
export interface Clock {
  now(): number;
  sleep(ms: number): Promise<void>;
}

export const realClock: Clock = { now: () => Date.now(), sleep: (ms) => Bun.sleep(ms) };

const DEFAULT_KILL_GRACE_MS = 10_000;

/** Env override for the KILL grace, so a test need not wait the default. */
export const KILL_GRACE_ENV = "OVERBRIDGE_CHECK_KILL_GRACE_MS";

function killGraceMs(env: NodeJS.ProcessEnv = process.env): number {
  const raw = env[KILL_GRACE_ENV] ?? "";

  return /^[1-9][0-9]*$/.test(raw) ? Number(raw) : DEFAULT_KILL_GRACE_MS;
}

export const queueDir = () => join(metaDir(), "check-queue");

/** Zero-padded so the file names sort in queue order. */
export const ticketName = (t: Pick<Ticket, "queuedAtMs" | "pid">) => `${String(t.queuedAtMs).padStart(15, "0")}-${t.pid}.json`;

export type TicketComparator = (a: Ticket, b: Ticket) => number;

export const byQueueOrder: TicketComparator = (a, b) => a.queuedAtMs - b.queuedAtMs || a.pid - b.pid;

/** A ticket's place in the queue: the check queue view's override, else its class rank and when it was queued. */
export const ticketKey = (t: Ticket, overrides: QueueOverrides = {}) => overrides[ticketName(t)] ?? defaultKey(t.rank ?? 0, t.queuedAtMs);

export const queueComparator =
  (overrides: QueueOverrides = {}): TicketComparator =>
  (a, b) =>
    ticketKey(a, overrides) - ticketKey(b, overrides) || byQueueOrder(a, b);

/** An older overbridge sorts by time only, so while one of its tickets (no `rank`) is queued, every process sorts by time. */
export const comparatorFor = (tickets: readonly Ticket[], overrides: QueueOverrides): TicketComparator =>
  tickets.some((t) => t.rank === undefined) ? byQueueOrder : queueComparator(overrides);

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

  const tickets = names.flatMap((name) => {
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

/** Tickets whose owner is alive, in queue order, and the ones left by dead owners; every owner is looked up in one batch. */
export function splitLive(tickets: Ticket[]): SplitQueue {
  const alive = pidsAlive(tickets.map((t) => t.pid));

  return { live: tickets.filter((t) => alive.has(t.pid)), dead: tickets.filter((t) => !alive.has(t.pid)) };
}

const isRunning = (t: Ticket) => t.runPid !== undefined;

export interface QueueView {
  running: Ticket[];
  waiting: Ticket[];
}

/** The running tickets and the ones waiting, each in queue order. */
export const queueView = (tickets: Ticket[]): QueueView => ({ running: tickets.filter(isRunning), waiting: tickets.filter((t) => !isRunning(t)) });

/** The live queue as the sidebar and the @perf check queue view show it. */
export function readQueue(dir = queueDir(), overrides: QueueOverrides = readOverrides(dir)): QueueView {
  const { live } = splitLive(readTickets(dir, overrides));
  const sorted = live.toSorted(comparatorFor(live, overrides));

  return queueView(sorted);
}

const signalGroup = (pgid: number, signal: NodeJS.Signals) => {
  try {
    process.kill(-pgid, signal);
  } catch {
    // the group is already gone
  }
};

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

/** Time an owner gets to stop its run (it ends in KILL) before `stopChecksFor` kills the group itself. */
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
