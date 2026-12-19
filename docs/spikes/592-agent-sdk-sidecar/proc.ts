// RSS, PSS and CPU of a process tree from /proc: the sidecar is the host process plus the claude child it spawns.
import { readdirSync, readFileSync } from "node:fs";

const CLOCK_TICKS_PER_SECOND = 100;

export type Sample = { rssKb: number; pssKb: number; cpuSeconds: number; processes: number };

function parentOf(pid: number): number | undefined {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    // The command name sits in parentheses and may hold spaces, so fields start after the last ')'.
    const fields = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
    return Number(fields[1]);
  } catch {
    return undefined;
  }
}

export function tree(root: number): number[] {
  const parents = new Map<number, number>();
  for (const name of readdirSync("/proc")) {
    if (!/^\d+$/.test(name)) continue;
    const parent = parentOf(Number(name));
    if (parent !== undefined) parents.set(Number(name), parent);
  }
  const found = [root];
  for (let index = 0; index < found.length; index += 1) {
    for (const [pid, parent] of parents) if (parent === found[index] && !found.includes(pid)) found.push(pid);
  }
  return found.filter((pid) => parents.has(pid));
}

function kbOf(text: string, key: string): number {
  const match = new RegExp(`^${key}:\\s+(\\d+) kB`, "m").exec(text);
  return match ? Number(match[1]) : 0;
}

export function sample(roots: number[], descendants = true): Sample {
  let rssKb = 0;
  let pssKb = 0;
  let ticks = 0;
  let processes = 0;
  for (const pid of new Set(descendants ? roots.flatMap(tree) : roots)) {
    try {
      const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
      const fields = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
      ticks += Number(fields[11]) + Number(fields[12]);
      rssKb += kbOf(readFileSync(`/proc/${pid}/status`, "utf8"), "VmRSS");
      pssKb += kbOf(readFileSync(`/proc/${pid}/smaps_rollup`, "utf8"), "Pss");
      processes += 1;
    } catch {
      // The process ended between the scan and the read.
    }
  }
  return { rssKb, pssKb, cpuSeconds: ticks / CLOCK_TICKS_PER_SECOND, processes };
}

export const cpuPercent = (from: Sample, to: Sample, seconds: number): number =>
  Math.round(((to.cpuSeconds - from.cpuSeconds) / seconds) * 1000) / 10;
