import type { HistoryRecord, HookImpl, JobRecord } from "./history";
import { percentile } from "./review-metrics";

/** Per-job time, folded at read time from the `JobRecord`s the server writes. Pure. */

export interface JobRow {
  job: string;
  impl: HookImpl;
  runs: number;
  p50Ms: number;
  p95Ms: number;
  maxMs: number;
  totalMs: number;
  /** Share of the window the job was running (0-1), when the window is known. */
  busy?: number;
  timeouts: number;
  errors: number;
  skipped: number;
  /** Cpu, child processes and `gh` calls over the runs that recorded them (`src/job-meter.ts`). */
  cpuMs: number;
  children: number;
  gh: number;
}

export const jobRecords = (records: readonly HistoryRecord[]): JobRecord[] => records.flatMap((r) => (r.kind === "job" ? [r] : []));

const sum = (runs: readonly JobRecord[], pick: (r: JobRecord) => number | undefined): number => runs.reduce((a, r) => a + (pick(r) ?? 0), 0);

/** A record from before `impl` existed ran in TypeScript. */
const implOf = (r: Pick<JobRecord, "impl">): HookImpl => r.impl ?? "ts";

/** One row per job and implementation, most time first. `windowMs` turns the total into a busy share. */
export function jobRows(records: readonly JobRecord[], windowMs?: number): JobRow[] {
  const groups = new Map<string, { job: string; impl: HookImpl; all: JobRecord[] }>();

  for (const r of records) {
    const key = `${r.job}\0${implOf(r)}`;
    const group = groups.get(key);

    if (group) group.all.push(r);
    else groups.set(key, { job: r.job, impl: implOf(r), all: [r] });
  }

  return [...groups.entries()]
    .map(([, { job, impl, all }]): JobRow => {
      const ran = all.filter((r) => r.outcome !== "skipped");
      const times = ran.map((r) => r.ms);
      const totalMs = times.reduce((a, b) => a + b, 0);

      const row: JobRow = {
        job,
        impl,
        runs: ran.length,
        p50Ms: percentile(times, 50) ?? 0,
        p95Ms: percentile(times, 95) ?? 0,
        maxMs: times.length ? Math.max(...times) : 0,
        totalMs,
        timeouts: ran.filter((r) => r.outcome === "timeout").length,
        errors: ran.filter((r) => r.outcome === "error").length,
        skipped: all.length - ran.length,
        cpuMs: sum(ran, (r) => r.cpuMs),
        children: sum(ran, (r) => r.children),
        gh: sum(ran, (r) => r.gh),
      };

      if (windowMs !== undefined && windowMs > 0) row.busy = Math.min(1, totalMs / windowMs);

      return row;
    })
    .sort((a, b) => b.totalMs - a.totalMs || a.job.localeCompare(b.job) || a.impl.localeCompare(b.impl));
}

const msText = (n: number) => (n >= 1000 ? `${(n / 1000).toFixed(1)}s` : `${Math.round(n)}ms`);

/** The `--by jobs` text. */
export function jobLines(rows: readonly JobRow[]): string[] {
  if (rows.length === 0) return ["no job runs recorded yet: the server records each periodic pass"];

  const width = Math.max(10, ...rows.map((r) => r.job.length));
  const lines = [`${"job".padEnd(width)} ${"impl".padEnd(4)} ${"runs".padStart(6)} ${"p50".padStart(7)} ${"p95".padStart(7)} ${"max".padStart(7)} ${"total".padStart(8)} ${"busy".padStart(6)} ${"timeout".padStart(8)} ${"error".padStart(6)} ${"skipped".padStart(8)} ${"cpu".padStart(7)} ${"children".padStart(9)} ${"gh".padStart(6)}`];

  for (const r of rows) {
    const busy = r.busy === undefined ? "-" : `${(r.busy * 100).toFixed(1)}%`;

    lines.push(`${r.job.padEnd(width)} ${r.impl.padEnd(4)} ${String(r.runs).padStart(6)} ${msText(r.p50Ms).padStart(7)} ${msText(r.p95Ms).padStart(7)} ${msText(r.maxMs).padStart(7)} ${msText(r.totalMs).padStart(8)} ${busy.padStart(6)} ${String(r.timeouts).padStart(8)} ${String(r.errors).padStart(6)} ${String(r.skipped).padStart(8)} ${msText(r.cpuMs).padStart(7)} ${String(r.children).padStart(9)} ${String(r.gh).padStart(6)}`);
  }

  return lines;
}
