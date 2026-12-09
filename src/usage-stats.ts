import { fileStore, type HistoryStore } from "./history";
import { join } from "node:path";
import { metaDir } from "./paths";
import type { WorkingHours } from "./working-hours";
import {
  bucketSeries,
  foldLimit,
  foldMachine,
  foldUsage,
  GAP_INTERVALS,
  LIMITS_KEY,
  type LimitSampleRecord,
  type LimitStats,
  type LimitWindow,
  MACHINE_KEY,
  type MachineSampleRecord,
  type MachineStats,
  type Stat,
  type UsageSampleRecord,
} from "./usage-series";

/**
 * The usage series (`src/usage-series.ts`) as the Stats views and exports show them: a row per workspace and the
 * machine's summary with a bucketed series for a sparkline. Pure over the records; `readSeries` is the one read.
 */

/** Each series file is cut to its newest half past this size. The machine file is the largest, about 330 KB a day at one sample a minute, so this keeps 24 to 48 days of it. */
export const USAGE_MAX_BYTES = 16 * 1024 * 1024;

export const usageHistoryDir = () => join(metaDir(), "usage-history");

/** The usage series store: workspace names and `@machine` as keys, in a folder of their own so they never crowd out the workspace history. */
export const usageStore = (dir = usageHistoryDir()): HistoryStore => fileStore(dir, USAGE_MAX_BYTES);

/** Every workspace's samples and the machine's, read once for all windows. */
export interface Series {
  workspaces: Map<string, UsageSampleRecord[]>;
  machine: MachineSampleRecord[];
  /** Claude's usage limits (`@limits`). */
  limits: LimitSampleRecord[];
}

/** Gap allowed between samples for an interval, ms. */
export const gapMsFor = (intervalSeconds: number): number => intervalSeconds * 1000 * GAP_INTERVALS;

/** Buckets in a machine series: one sparkline cell each. */
export const SERIES_BUCKETS = 60;

export const emptySeries = (): Series => ({ workspaces: new Map(), machine: [], limits: [] });

/** Read every series of the usage store. */
export function readSeries(store: HistoryStore): Series {
  const series = emptySeries();

  for (const key of store.workspaces()) {
    const records = store.read(key);

    if (key === MACHINE_KEY) {
      series.machine = records.filter((r): r is MachineSampleRecord => r.kind === "machine-sample");
    } else if (key === LIMITS_KEY) {
      series.limits = records.filter((r): r is LimitSampleRecord => r.kind === "limit-sample");
    } else {
      const samples = records.filter((r): r is UsageSampleRecord => r.kind === "usage-sample");

      if (samples.length) series.workspaces.set(key, samples);
    }
  }

  return series;
}

/** One workspace over a window, with its newest sample as "now". */
export interface UsageRow {
  ws: string;
  samples: number;
  coveredMs: number;
  memKb: Stat;
  cpu: Stat;
  procsMax: number;
  lastAt: number;
  lastMemKb: number;
  lastCpu: number;
  lastProcs: number;
}

/** A row per workspace with samples in [from, to], the most memory first. */
export function usageRows(series: Series, from: number, to: number, gapMs: number): UsageRow[] {
  return [...series.workspaces]
    .flatMap(([ws, records]) => {
      const s = foldUsage(records, from, to, gapMs);

      return s ? [{ ws, samples: s.samples, coveredMs: s.coveredMs, memKb: s.memKb, cpu: s.cpu, procsMax: s.procsMax, lastAt: s.last.at, lastMemKb: s.last.rssKb, lastCpu: s.last.cpu, lastProcs: s.last.procs }] : [];
    })
    .toSorted((a, b) => b.lastMemKb - a.lastMemKb || a.ws.localeCompare(b.ws));
}

/** The machine over a window, with bucketed series (null where no sample falls) for the sparkline rows. */
export interface MachineView {
  stats: MachineStats;
  from: number;
  to: number;
  cpu: (number | null)[];
  mem: (number | null)[];
  load: (number | null)[];
  stall: (number | null)[];
}

/** The machine's view of [from, to]; an all-time window (`from` 0) starts its series at the first sample. */
export function machineView(series: Series, from: number, to: number, gapMs: number): MachineView | undefined {
  const stats = foldMachine(series.machine, from, to, gapMs);

  if (!stats) return undefined;

  const start = from > 0 ? from : (series.machine[0]?.at ?? to);
  const cells = (value: (r: MachineSampleRecord) => number | undefined) => bucketSeries(series.machine, value, start, to, SERIES_BUCKETS).map((v) => v ?? null);

  return {
    stats,
    from: start,
    to,
    cpu: cells((r) => r.cpu),
    mem: cells((r) => r.memUsedPercent),
    load: cells((r) => r.load1),
    stall: cells((r) => r.psiMemory),
  };
}

/** Claude's usage limits over a window: each open window's fold and a bucketed series for a sparkline. Both windows are unset with no sample. */
export interface LimitsView {
  from: number;
  to: number;
  fiveHour?: LimitStats;
  weekly?: LimitStats;
  fiveHourSeries: (number | null)[];
  weeklySeries: (number | null)[];
  workingHours?: WorkingHours;
}

/** The limits over [from, to]; an all-time window (`from` 0) starts its series at the first sample. */
export function limitsView(series: Series, from: number, to: number, gapMs: number, workingHours?: WorkingHours): LimitsView {
  const start = from > 0 ? from : (series.limits[0]?.at ?? to);
  const stat = (w: LimitWindow) => foldLimit(series.limits, w, from, to, gapMs, workingHours);
  const cells = (w: LimitWindow) => bucketSeries(series.limits, (r) => r[w]?.pct, start, to, SERIES_BUCKETS).map((v) => v ?? null);
  const fiveHour = stat("fiveHour");
  const weekly = stat("weekly");

  return { from: start, to, ...(fiveHour && { fiveHour }), ...(weekly && { weekly }), fiveHourSeries: cells("fiveHour"), weeklySeries: cells("weekly"), ...(workingHours && { workingHours }) };
}

/** Whether a limits view has anything to show. */
export const hasLimits = (v: LimitsView | undefined): v is LimitsView => v !== undefined && (v.fiveHour !== undefined || v.weekly !== undefined);
