import type { Stat } from "./usage-series";
import { foldMachine, foldUsage } from "./usage-series";
import type { Series } from "./usage-stats";

/** The usage series as stats-export lines (`usage`, one per workspace; `machine`, one). Pure. */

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

/** One `usage` line per workspace with samples in [since, now], by name, then the `machine` line when there are machine samples. */
export function usageExportLines(series: Series, now: number, since: number | undefined, gapMs: number): (UsageExportLine | MachineExportLine)[] {
  const from = since ?? 0;

  const usage = [...series.workspaces]
    .toSorted(([a], [b]) => a.localeCompare(b))
    .flatMap(([workspace, records]): UsageExportLine[] => {
      const s = foldUsage(records, from, now, gapMs);

      return s ? [{ usage: { workspace, samples: s.samples, covered_ms: s.coveredMs, memory_kb: stat(s.memKb), cpu_percent: stat(s.cpu), processes_max: s.procsMax, last_seen: iso(s.last.at) } }] : [];
    });

  const m = foldMachine(series.machine, from, now, gapMs);

  if (!m) return usage;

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

  return [...usage, { machine: line }];
}
