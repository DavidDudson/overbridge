

/** What the @perf dashboard shows of the reclaimer: per workspace, how often it ended or stopped a build/test tree and why. Pure. */

export interface ReclaimRow {
  ws: string;
  /** Trees ended (a workspace over its limit, or the machine-wide loop's kill). */
  count: number;
  cpu: number;
  memory: number;
  /** Trees the machine-wide loop stopped (SIGSTOP), reniced, and how long the stopped ones slept in all (ms). */
  slept: number;
  reniced: number;
  sleptMs: number;
  /** Epoch ms of the latest action, and what it acted on. */
  lastAt: number;
  last: string;
}

const minutes = (ms: number) => `${Math.round(ms / 60_000)}m`;

/** One line per workspace: `ws  3 reclaims (2 cpu, 1 memory) · 2 asleep 7m · 1 reniced  last: kill nx`. */
export function reclaimLines(rows: readonly ReclaimRow[]): string[] {
  return rows.map((r) => {
    const extra = [r.slept ? `${r.slept} asleep ${minutes(r.sleptMs)}` : "", r.reniced ? `${r.reniced} reniced` : ""].filter(Boolean).join(", ");

    return `${r.ws.padEnd(28).slice(0, 28)} ${String(r.count).padStart(3)} reclaim${r.count === 1 ? " " : "s"} (${r.cpu} cpu, ${r.memory} memory)${extra ? ` · ${extra}` : ""}  last: ${r.last.slice(0, 60)}`;
  });
}
