import type { CheckRecord, HistoryRecord } from "./history";
import { addWaits, totalWaitMs, type WaitsMs } from "./wait-cause";

/**
 * How hard the check queue was pressed, from `overbridge check` history alone (every workspace's runs share one queue). A
 * run's record says when it ended, how long it ran and how long it queued, so its intervals are known: queued from
 * `start` to `runStart`, running until `end`. From those, per hour of the day: how many runs there were, how many waited,
 * how long, how many checks were already in the system when a waiting one joined (its queue depth), and how much of the
 * wait was the `max-parallel` cap (every slot taken) against the gate (a slot was free, so the load or CPU limits, or the
 * order of the queue, held it back). Runs that recorded what held them (`CheckRecord.waitsMs`) are summed by cause too; the
 * rest of the wait is `unattributedMs`.
 */

/** One run's intervals, in epoch ms. */
export interface RunSpan {
  ws: string;
  repo: string;
  /** Joined the queue. */
  start: number;
  /** Left the queue and started running. */
  runStart: number;
  end: number;
  /** The wait split by cause, when the run recorded it. */
  waitsMs?: WaitsMs;
}

/** The runs in `records`, with the workspace each came from. */
export function runSpans(ws: string, records: readonly HistoryRecord[]): RunSpan[] {
  return records.flatMap((r): RunSpan[] => {
    if (r.kind !== "check") return [];
    const runStart = r.at - r.runMs;

    const span: RunSpan = { ws, repo: r.repo, start: runStart - r.queuedMs, runStart, end: r.at };

    if (r.waitsMs) {
      span.waitsMs = r.waitsMs;
    }

    return [span];
  });
}

/** What happened to one run that waited. */
export interface WaitFacts {
  /** Checks queued or running when it joined the queue. */
  depth: number;
  waitedMs: number;
  /** The part of the wait with every slot taken (`max-parallel` running); undefined without a cap. */
  capMs?: number;
  /** The rest of the wait: a slot was free, so the load or CPU gate, or the queue order, held it. */
  gateMs?: number;
}

/** Runs that were running (not queued) at `t`, other than `self`. */
const runningAt = (spans: readonly RunSpan[], self: RunSpan, t: number) => spans.filter((o) => o !== self && o.runStart <= t && t < o.end).length;

/** The depth and wait split of one run that waited. */
function waitFacts(spans: readonly RunSpan[], run: RunSpan, maxParallel?: number): WaitFacts {
  const waitedMs = run.runStart - run.start;
  const depth = spans.filter((o) => o !== run && o.start <= run.start && run.start < o.end).length;
  const facts: WaitFacts = { depth, waitedMs };

  if (maxParallel === undefined) return facts;
  // sweep the wait: the running count only changes where another run starts or ends
  const points = new Set<number>([run.start, run.runStart]);

  for (const o of spans) {
    if (o === run) continue;

    for (const t of [o.runStart, o.end]) if (t > run.start && t < run.runStart) points.add(t);
  }

  const ordered = [...points].sort((a, b) => a - b);
  let capMs = 0;

  for (let i = 0; i + 1 < ordered.length; i++) {
    if (runningAt(spans, run, ordered[i]!) >= maxParallel) capMs += ordered[i + 1]! - ordered[i]!;
  }

  return { ...facts, capMs, gateMs: Math.max(0, waitedMs - capMs) };
}

/** One hour of the day's check traffic. */
interface HourPressure {
  hour: number;
  runs: number;
  /** Runs that queued at all. */
  waited: number;
  queuedMs: number;
  maxQueuedMs: number;
  /** Sum of the queue depths of the runs that waited; divide by `waited` for the mean. */
  depthSum: number;
  maxDepth: number;
  capMs: number;
  gateMs: number;
  /** Recorded wait by cause. */
  waitsMs: WaitsMs;
  /** Wait with no recorded cause: older records, or the part a run did not measure. */
  unattributedMs: number;
  untrackedMs: number;
}

export interface CheckPressure {
  /** The `max-parallel` cap the split used; undefined when none was known, and then there is no cap/gate split. */
  maxParallel?: number;
  runs: number;
  waited: number;
  queuedMs: number;
  maxDepth: number;
  capMs: number;
  gateMs: number;
  /** Recorded wait by cause. */
  waitsMs: WaitsMs;
  /** Wait with no recorded cause: older records, or the part a run did not measure. */
  unattributedMs: number;
  untrackedMs?: number;
  /** Hours of the day (0-23) that had any run, in order. */
  hours: HourPressure[];
}

export const emptyPressure = (): CheckPressure => ({ runs: 0, waited: 0, queuedMs: 0, maxDepth: 0, capMs: 0, gateMs: 0, waitsMs: {}, unattributedMs: 0, untrackedMs: 0, hours: [] });

interface WaitSplit {
  unattributedMs: number;
  untrackedMs: number;
}

type WaitSums = Pick<CheckPressure, "waited" | "queuedMs" | "maxDepth" | "capMs" | "gateMs" | "waitsMs" | "unattributedMs" | "untrackedMs">;

function addWait(into: WaitSums, f: WaitFacts, recorded: WaitsMs, split: WaitSplit): void {
  into.waited++;
  into.queuedMs += f.waitedMs;
  into.maxDepth = Math.max(into.maxDepth, f.depth);
  into.capMs += f.capMs ?? 0;
  into.gateMs += f.gateMs ?? 0;
  into.waitsMs = addWaits(into.waitsMs, recorded);
  into.unattributedMs += split.unattributedMs;
  into.untrackedMs = (into.untrackedMs ?? 0) + split.untrackedMs;
}

/** Fold one run that waited into its hour and the total. `recordedWaits` is the run's wait by cause, when it recorded any. */
function foldWait(h: HourPressure, total: CheckPressure, f: WaitFacts, recordedWaits: WaitsMs | undefined): void {
  const recorded = recordedWaits ?? {};
  const restMs = Math.max(0, f.waitedMs - totalWaitMs(recorded));
  const split: WaitSplit = { unattributedMs: recordedWaits ? restMs : 0, untrackedMs: recordedWaits ? 0 : restMs };

  h.maxQueuedMs = Math.max(h.maxQueuedMs, f.waitedMs);
  h.depthSum += f.depth;
  addWait(h, f, recorded, split);
  addWait(total, f, recorded, split);
}

/** Queue pressure over every workspace's runs. `hourOf` maps a time to its hour of the day (local time by default). */
export function checkPressure(spans: readonly RunSpan[], o: { maxParallel?: number | undefined; hourOf?: ((ms: number) => number) | undefined } = {}): CheckPressure {
  const hourOf = o.hourOf ?? ((ms: number) => new Date(ms).getHours());
  const hours = new Map<number, HourPressure>();
  const total: CheckPressure = emptyPressure();

  if (o.maxParallel !== undefined) total.maxParallel = o.maxParallel;

  for (const run of spans) {
    const hour = hourOf(run.start);
    const h = hours.get(hour) ?? { hour, runs: 0, waited: 0, queuedMs: 0, maxQueuedMs: 0, depthSum: 0, maxDepth: 0, capMs: 0, gateMs: 0, waitsMs: {}, unattributedMs: 0, untrackedMs: 0 };
    h.runs++;
    total.runs++;

    if (run.runStart > run.start) foldWait(h, total, waitFacts(spans, run, o.maxParallel), run.waitsMs);

    hours.set(hour, h);
  }

  total.hours = [...hours.values()].sort((a, b) => a.hour - b.hour);

  return total;
}

/** The queue facts of one check run, for the export: its depth when it joined and, with a cap, the wait split. Undefined when it did not wait. */
export function runWait(spans: readonly RunSpan[], r: Pick<CheckRecord, "at" | "runMs" | "queuedMs" | "repo">, ws: string, maxParallel?: number): WaitFacts | undefined {
  const runStart = r.at - r.runMs;
  const run = spans.find((s) => s.ws === ws && s.repo === r.repo && s.end === r.at && s.runStart === runStart);

  return run && r.queuedMs > 0 ? waitFacts(spans, run, maxParallel) : undefined;
}
