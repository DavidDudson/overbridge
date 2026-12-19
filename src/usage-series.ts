import { FIVE_HOUR_SECS, WEEK_SECS } from "./limits";

/**
 * The resource-usage series: one sample per workspace and one for the machine every `perf.usage-interval-seconds`, kept in
 * `<meta>/usage-history` (not the workspace history, so a month of samples never pushes out its turns). Pure: the recorder
 * (`src/usage-record.ts`) does the I/O, and the folds here are time-weighted and never invent a sample across a gap.
 */

/** One workspace's (or orchestration tab's) processes at one moment. */
export interface UsageSampleRecord {
  kind: "usage-sample";
  at: number;
  /** Resident memory of every process of the group, kB (shared pages count once per process). */
  rssKb: number;
  /** CPU share over the pass's last interval, percent of one core. */
  cpu: number;
  procs: number;
}

/** The whole machine at one moment. */
export interface MachineSampleRecord {
  kind: "machine-sample";
  at: number;
  /** Busy share of every core since the last record, percent; unset on a first sample or after a gap. */
  cpu?: number;
  /** One-minute load average. */
  load1?: number;
  memUsedPercent: number;
  memAvailKb: number;
  memTotalKb: number;
  swapUsedPercent: number;
  /** PSI avg10 "some" for memory, CPU and IO, percent (Linux). */
  psiMemory?: number;
  psiCpu?: number;
  psiIo?: number;
}

/** One usage-limit window as Claude's statusline reported it. */
interface LimitPoint {
  /** Percent of the window's limit used. */
  pct: number;
  /** When the window resets, epoch seconds. */
  resetsAt: number;
}

/** Claude's usage limits at one moment (`src/limits.ts`): the session (five-hour) and weekly windows. A window that was unknown or already over is absent. */
export interface LimitSampleRecord {
  kind: "limit-sample";
  /** When the statusline wrote the limits, ms. */
  at: number;
  fiveHour?: LimitPoint;
  weekly?: LimitPoint;
}

export type LimitWindow = "fiveHour" | "weekly";

export const LIMIT_WINDOWS: readonly LimitWindow[] = ["fiveHour", "weekly"];

export const LIMIT_WINDOW_SECS: Record<LimitWindow, number> = { fiveHour: FIVE_HOUR_SECS, weekly: WEEK_SECS };


/** Average, 95th percentile and maximum of one measure. */
export interface Stat {
  avg: number;
  p95: number;
  max: number;
}

/** A measure and the time it held, ms. */
interface Weighted {
  v: number;
  w: number;
}

/** A sample's weight is the time until the next one (or the window's end), capped so a gap is not filled in. */
function weigh<T extends { at: number }>(rows: readonly T[], value: (r: T) => number | undefined, to: number, maxGapMs: number): Weighted[] {
  return rows.flatMap((r, i) => {
    const v = value(r);

    if (v === undefined) return [];

    const next = rows[i + 1]?.at ?? to;

    return [{ v, w: Math.max(0, Math.min(next - r.at, maxGapMs)) }];
  });
}

/** Time-weighted stat of the points; undefined with no point. A single instant (every weight 0) weighs its points alike. */
export function statOf(points: readonly Weighted[]): Stat | undefined {
  if (!points.length) return undefined;

  const total = points.reduce((t, p) => t + p.w, 0);
  const pts = total > 0 ? points.filter((p) => p.w > 0) : points.map((p) => ({ v: p.v, w: 1 }));
  const sum = total > 0 ? total : pts.length;
  const sorted = pts.toSorted((a, b) => a.v - b.v);
  let seen = 0;
  let p95 = sorted[sorted.length - 1]!.v;

  for (const p of sorted) {
    seen += p.w;

    if (seen >= sum * 0.95 - 1e-9) {
      p95 = p.v;
      break;
    }
  }

  return { avg: pts.reduce((t, p) => t + p.v * p.w, 0) / sum, p95, max: Math.max(...points.map((p) => p.v)) };
}

const inWindow = <T extends { at: number }>(rows: readonly T[], from: number, to: number) => rows.filter((r) => r.at >= from && r.at <= to).toSorted((a, b) => a.at - b.at);

/** One workspace's usage over a window. */
export interface UsageStats {
  samples: number;
  /** Time the samples cover (never across a gap). */
  coveredMs: number;
  memKb: Stat;
  cpu: Stat;
  procsMax: number;
  /** The newest sample in the window. */
  last: UsageSampleRecord;
}

/** Fold a workspace's samples in [from, to]; undefined when it has none. */
export function foldUsage(records: readonly UsageSampleRecord[], from: number, to: number, maxGapMs: number): UsageStats | undefined {
  const rows = inWindow(records, from, to);
  const last = rows[rows.length - 1];

  if (!last) return undefined;

  const mem = weigh(rows, (r) => r.rssKb, to, maxGapMs);

  return {
    samples: rows.length,
    coveredMs: mem.reduce((t, p) => t + p.w, 0),
    memKb: statOf(mem)!,
    cpu: statOf(weigh(rows, (r) => r.cpu, to, maxGapMs))!,
    procsMax: Math.max(...rows.map((r) => r.procs)),
    last,
  };
}

/** The machine over a window. */
export interface MachineStats {
  samples: number;
  coveredMs: number;
  /** Time under pressure, ms of covered time. */
  pressureMs: number;
  cpu?: Stat;
  load1?: Stat;
  memUsedPercent: Stat;
  swapUsedPercent: Stat;
  /** The lowest available memory seen, kB. */
  memAvailMinKb: number;
  last: MachineSampleRecord;
}

/** One limit window over a time window. */
export interface LimitStats {
  samples: number;
  coveredMs: number;
  /** Percent of the limit used: time-weighted average, 95th percentile and the peak (max). */
  pct: Stat;
  /** The newest sample's reading. */
  last: { at: number; pct: number; resetsAt: number };
  /** Distinct windows (resets) the samples span. */
  windows: number;
  /** Percent of the limit per hour, averaged over the elapsed part of the newest window; unset in its first tenth, where it is noise. */
  burnPerHour?: number;
  /** Hours from the newest sample until the limit is reached at that burn (0 when already there); unset with no burn. */
  hoursToLimit?: number;
  /** Percent used at the reset if the burn holds. */
  projectedPct?: number;
  /** The limit would be reached before the window resets. */
  hitsLimit: boolean;
}

