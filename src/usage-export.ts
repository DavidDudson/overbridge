import type { Stat } from "./usage-series";
import { foldLimit, foldMachine, foldUsage, LIMIT_WINDOWS, type LimitWindow } from "./usage-series";
import type { Series } from "./usage-stats";
import type { WorkingHours } from "./working-hours";

/** The usage series as stats-export lines (`usage`, one per workspace; `machine`, one; `limit`, one per Claude usage-limit window). Pure. */

const stat = (s: Stat) => ({ avg: round(s.avg), p95: round(s.p95), max: round(s.max) });
const round = (n: number) => Math.round(n * 100) / 100;
const iso = (ms: number) => new Date(ms).toISOString();

export interface UsageExportLine {
  usage: {
    workspace: string;
    samples: number;
    /** Time the samples cover, ms: never across a gap. */
    covered_ms: number;
    memory_kb: Stat;
    cpu_percent: Stat;
    processes_max: number;
    last_seen: string;
  };
}

export interface MachineExportLine {
  machine: {
    samples: number;
    covered_ms: number;
    /** Covered time spent under pressure, ms. */
    pressure_ms: number;
    cpu_percent?: Stat;
    load1?: Stat;
    memory_used_percent: Stat;
    swap_used_percent: Stat;
    memory_available_min_kb: number;
    memory_total_kb: number;
    last_seen: string;
  };
}

/** One Claude usage-limit window over the export's range. */
export interface LimitExportLine {
  limit: {
    /** `session` (the five-hour window) or `weekly`. */
    window: "session" | "weekly";
    samples: number;
    covered_ms: number;
    /** Percent of the limit used over the samples. `max` is the peak. */
    percent_used: Stat;
    /** The newest sample's reading and when its window resets. */
    current_percent: number;
    resets_at: string;
    /** Distinct windows the samples span. */
    windows: number;
    /** Percent per hour over the elapsed part of the newest window; absent in its first tenth. */
    burn_percent_per_hour?: number;
    /** Hours from the newest sample to the limit at that burn; 0 when reached; absent with no burn. */
    hours_to_limit?: number;
    /** Percent used at the reset if the burn holds. */
    projected_percent_at_reset?: number;
    /** The limit would be reached before the reset. */
    hits_limit: boolean;
    last_seen: string;
  };
}

const WINDOW_NAME: Record<LimitWindow, "session" | "weekly"> = { fiveHour: "session", weekly: "weekly" };

/** One `limit` line per limit window with samples in [since, now]. */
export function limitExportLines(series: Series, now: number, since: number | undefined, gapMs: number, workingHours?: WorkingHours): LimitExportLine[] {
  return LIMIT_WINDOWS.flatMap((w): LimitExportLine[] => {
    const s = foldLimit(series.limits, w, since ?? 0, now, gapMs, workingHours);

    if (!s) return [];

    return [
      {
        limit: {
          window: WINDOW_NAME[w],
          samples: s.samples,
          covered_ms: s.coveredMs,
          percent_used: stat(s.pct),
          current_percent: s.last.pct,
          resets_at: iso(s.last.resetsAt * 1000),
          windows: s.windows,
          ...(s.burnPerHour !== undefined && { burn_percent_per_hour: s.burnPerHour }),
          ...(s.hoursToLimit !== undefined && { hours_to_limit: s.hoursToLimit }),
          ...(s.projectedPct !== undefined && { projected_percent_at_reset: s.projectedPct }),
          hits_limit: s.hitsLimit,
          last_seen: iso(s.last.at),
        },
      },
    ];
  });
}

/** One `usage` line per workspace with samples in [since, now], by name, then the `machine` line when there are machine samples, then a `limit` line per Claude usage-limit window. */
export function usageExportLines(series: Series, now: number, since: number | undefined, gapMs: number, workingHours?: WorkingHours): (UsageExportLine | MachineExportLine | LimitExportLine)[] {
  const from = since ?? 0;

  const usage = [...series.workspaces]
    .toSorted(([a], [b]) => a.localeCompare(b))
    .flatMap(([workspace, records]): UsageExportLine[] => {
      const s = foldUsage(records, from, now, gapMs);

      return s ? [{ usage: { workspace, samples: s.samples, covered_ms: s.coveredMs, memory_kb: stat(s.memKb), cpu_percent: stat(s.cpu), processes_max: s.procsMax, last_seen: iso(s.last.at) } }] : [];
    });

  const m = foldMachine(series.machine, from, now, gapMs);

  const limits = limitExportLines(series, now, since, gapMs, workingHours);

  if (!m) return [...usage, ...limits];

  const line: MachineExportLine["machine"] = {
    samples: m.samples,
    covered_ms: m.coveredMs,
    pressure_ms: m.pressureMs,
    ...(m.cpu && { cpu_percent: stat(m.cpu) }),
    ...(m.load1 && { load1: stat(m.load1) }),
    memory_used_percent: stat(m.memUsedPercent),
    swap_used_percent: stat(m.swapUsedPercent),
    memory_available_min_kb: m.memAvailMinKb,
    memory_total_kb: m.last.memTotalKb,
    last_seen: iso(m.last.at),
  };

  return [...usage, { machine: line }, ...limits];
}
