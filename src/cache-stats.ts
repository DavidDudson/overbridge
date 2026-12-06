/**
 * Nx cache use per check command, folded from the `nx` field of check records (`overbridge check` tees an Nx run's output through
 * `nx-output.ts`). Records from before the field, and runs that were not Nx task runs, have none and are left out. Pure.
 */
import type { HistoryRecord } from "./history";

export interface CacheTally {
  command: string;
  runs: number;
  hit: number;
  miss: number;
  replay: number;
  /** Mean ms before the first task started, over the runs that recorded it. */
  startupMs: number;
  /** Total run time and the part of it before the first task. */
  runMs: number;
  startupTotalMs: number;
  /** Runs with the Nx daemon on, off, and unknown. */
  daemon: { on: number; off: number; unknown: number };
}

/** Check runs that recorded Nx cache counts, grouped by the command's leading words, most runs first. */
export function cacheTallies(records: readonly HistoryRecord[]): CacheTally[] {
  const groups = new Map<string, CacheTally & { startups: number }>();

  for (const r of records) {
    if (r.kind !== "check" || !r.nx) continue;

    const g = groups.get(r.command) ?? { command: r.command, runs: 0, hit: 0, miss: 0, replay: 0, startupMs: 0, runMs: 0, startupTotalMs: 0, daemon: { on: 0, off: 0, unknown: 0 }, startups: 0 };
    const nx = r.nx;

    g.runs++;
    g.hit += nx.hit;
    g.miss += nx.miss;
    g.replay += nx.replay;
    g.runMs += r.runMs;

    if (nx.startupMs !== undefined) {
      g.startupTotalMs += nx.startupMs;
      g.startups++;
    }

    g.daemon[nx.daemon === undefined ? "unknown" : nx.daemon ? "on" : "off"]++;
    groups.set(r.command, g);
  }

  return [...groups.values()]
    .map(({ startups, ...g }) => ({ ...g, startupMs: startups ? Math.round(g.startupTotalMs / startups) : 0 }))
    .sort((a, b) => b.runs - a.runs);
}

const secs = (ms: number) => (ms >= 10_000 ? `${Math.round(ms / 1000)}s` : `${(ms / 1000).toFixed(1)}s`);

export function cacheLines(records: readonly HistoryRecord[], limit = 25): string[] {
  const tallies = cacheTallies(records);

  return [
    "Nx check runs: tasks by cache result (hit restored from cache, replay cache hit with outputs already in place, miss ran), start-up before the first task, daemon on/off/unknown",
    "  runs   hit replay  miss  hit%  startup  of run  daemon      command",
    ...(tallies.length
      ? tallies.slice(0, limit).map((t) => {
          const tasks = t.hit + t.replay + t.miss;
          const rate = tasks ? Math.round(((t.hit + t.replay) / tasks) * 100) : 0;
          const share = t.runMs ? Math.round((t.startupTotalMs / t.runMs) * 100) : 0;

          return `  ${String(t.runs).padStart(4)} ${String(t.hit).padStart(5)} ${String(t.replay).padStart(6)} ${String(t.miss).padStart(5)} ${String(rate).padStart(4)}% ${secs(t.startupMs).padStart(8)} ${String(share).padStart(5)}%  ${`${t.daemon.on}/${t.daemon.off}/${t.daemon.unknown}`.padEnd(10)}  ${t.command}`;
        })
      : ["  no Nx runs recorded yet (only check runs through `overbridge check` while output is not a terminal)"]),
  ];
}
