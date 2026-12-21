import { existsSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { type CheckRecord, classifyCommand, commandGroup, commandLabel, redactCommand, type HistoryStore, historyStore } from "./history";
import { metaDir } from "./paths";
import { CheckResult, checkKey, recordCheckOutcome } from "./progress-facts";
import { type NxCache, type NxScan } from "./nx-output";
import { groupAlive, pidsAlive } from "./proc";
import type { CheckQueue } from "./project-config";
import { addWaits, totalWaitMs, WaitCause, type WaitsMs } from "./wait-cause";
import { isNumber, isRecord, type Json } from "./util";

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

/** Time as `waitForStart` sees it; tests drive it with a fake so the wait-seconds and max-parallel cases never sleep. The kill and stop waits still use real time. */
export interface Clock {
  now(): number;
  sleep(ms: number): Promise<void>;
}

export const realClock: Clock = { now: () => Date.now(), sleep: (ms) => Bun.sleep(ms) };

const DEFAULT_KILL_GRACE_MS = 10_000;

/** Env override for the KILL grace, so a test need not wait the default. Set it for the owner and for `stopChecksFor` alike. */
const KILL_GRACE_ENV = "OVERBRIDGE_CHECK_KILL_GRACE_MS";

/** How long `killGroup` waits after TERM before KILL: the env's positive integer, else the 10 s default. */
function killGraceMs(env: NodeJS.ProcessEnv = process.env): number {
  const raw = env[KILL_GRACE_ENV] ?? "";

  return /^[1-9][0-9]*$/.test(raw) ? Number(raw) : DEFAULT_KILL_GRACE_MS;
}

export const queueDir = () => join(metaDir(), "check-queue");

/** Zero-padded so the file names sort in queue order. */
export const ticketName = (t: Pick<Ticket, "queuedAtMs" | "pid">) => `${String(t.queuedAtMs).padStart(15, "0")}-${t.pid}.json`;

type TicketComparator = (a: Ticket, b: Ticket) => number;

/** Queue order by time alone, as an older overbridge sorts. */
const byQueueOrder: TicketComparator = (a, b) => a.queuedAtMs - b.queuedAtMs || a.pid - b.pid;

/** Wider than any `queuedAtMs`, so a class's keys never overlap the next class's. */
const CLASS_SPAN_MS = 1e14;

/** Sort keys an older check queue view set, by ticket file name; the Rust queue still reads the same file. */
type QueueOverrides = Readonly<Record<string, number>>;

const defaultKey = (rank: number, queuedAtMs: number) => rank * CLASS_SPAN_MS + queuedAtMs;

/** No `.json` suffix, so `readTickets` never reads it as a ticket. */
const OVERRIDES_FILE = "order.state";

/** The overrides for sorting; none when the file is missing or unreadable, so a bad file only loses manual moves. */
function readOverrides(dir: string): QueueOverrides {
  try {
    const parsed: unknown = JSON.parse(readFileSync(join(dir, OVERRIDES_FILE), "utf8"));

    return isRecord(parsed) ? Object.fromEntries(Object.entries(parsed).filter((e): e is [string, number] => isNumber(e[1]) && Number.isFinite(e[1]))) : {};
  } catch {
    return {};
  }
}

/** A ticket's place in the queue: the check queue view's override, else its class rank and when it was queued. */
const ticketKey = (t: Ticket, overrides: QueueOverrides = {}) => overrides[ticketName(t)] ?? defaultKey(t.rank ?? 0, t.queuedAtMs);

/** Queue order by class, then time, under the check queue view's overrides. */
const queueComparator =
  (overrides: QueueOverrides = {}): TicketComparator =>
  (a, b) =>
    ticketKey(a, overrides) - ticketKey(b, overrides) || byQueueOrder(a, b);

/**
 * The comparator every process agrees on for `tickets`. An older overbridge sorts by time only, so while one of its
 * tickets (no `rank`) is queued, every process sorts by time; two orders at once would leave each waiting on the other.
 */
const comparatorFor = (tickets: readonly Ticket[], overrides: QueueOverrides): TicketComparator =>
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
function splitQueue(tickets: Ticket[], alive: (pid: number) => boolean): SplitQueue {
  return { live: tickets.filter((t) => alive(t.pid)), dead: tickets.filter((t) => !alive(t.pid)) };
}

/** `splitQueue` with every owner looked up in one batch (`pidsAlive`). */
export function splitLive(tickets: Ticket[]): SplitQueue {
  const alive = pidsAlive(tickets.map((t) => t.pid));

  return splitQueue(tickets, (pid) => alive.has(pid));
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
function stopTicket(t: Ticket, dir = queueDir()) {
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

/** How a check run ended, from its exit code. */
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

