import { basename } from "node:path";
import { HEAVY_PROGRAMS } from "./heavy";
import { GroupKind, type ProcNode, type UsageGroup } from "./proc-usage";
import type { ReclaimConfig } from "./project-config";

/**
 * The reclaimer's decision, pure: a workspace that alone holds most of the machine's CPU or memory for several passes in a row
 * loses its heavy process trees (builds, test runs, bundlers), never the agent, the multiplexer, overbridge or an orchestration tab.
 */

export const ReclaimReason = { Cpu: "cpu", Memory: "memory" } as const;

export type ReclaimReason = (typeof ReclaimReason)[keyof typeof ReclaimReason];

/** How many passes in a row each workspace has been over a limit. */
export interface Streak {
  cpu: number;
  mem: number;
}

export interface ReclaimState {
  at: number;
  streaks: Record<string, Streak>;
}

/** Passes run every 20 s: samples closer than this are one observation, and a streak older than this has lapsed. */
const MIN_GAP_MS = 10_000;
const MAX_GAP_MS = 60_000;

export const emptyReclaimState = (): ReclaimState => ({ at: 0, streaks: {} });

/** The top of one heavy tree: everything below it goes with it. */
export interface HeavyRoot {
  pid: number;
  label: string;
  /** Processes in the tree, the root included. */
  procs: number;
  /** Every pid in the tree, children before parents. */
  pids: number[];
}

export interface Hog {
  ws: string;
  reason: ReclaimReason;
  /** The workspace's share of the machine's CPU (all cores = 100) and memory. */
  cpuPercent: number;
  memPercent: number;
  roots: HeavyRoot[];
}

const INTERPRETERS = new Set(["node", "nodejs", "bun", "deno"]);

/** Programs that are never a heavy root: the agent, overbridge, the multiplexer. They are walked through, since a check's build runs below `overbridge check`. */
const PROTECTED = new Set(["claude", "agy", "overbridge", "ws", "tmux", "zellij"]);

const stem = (word: string) => basename(word).replace(/\.[cm]?[jt]s$/, "");

/** The programs a process label runs: the executable, or for an interpreter the script it runs (`node nx.js run` is `nx`; `bun test`). */
export function programOf(label: string): string | undefined {
  const [exe, ...args] = label.trim().split(/\s+/);

  if (!exe) return undefined;

  const first = stem(exe);

  if (!INTERPRETERS.has(first)) return first;

  const script = args.find((a) => !a.startsWith("-"));

  if (script === undefined) return undefined;

  if (first === "bun" && script === "test") return "bun test";

  return stem(script);
}

/** Whether a process is a build or test tool, and not something that must outlive the reclaim. */
export function isHeavyProc(node: Pick<ProcNode, "label" | "comm">): boolean {
  const program = programOf(node.label) ?? node.comm;

  return !PROTECTED.has(program) && (HEAVY_PROGRAMS.has(program) || program === "ngcc");
}

export const isProtected = (node: Pick<ProcNode, "label" | "comm">) => PROTECTED.has(programOf(node.label) ?? node.comm);

/** Children before parents; a protected process (overbridge, the agent, the multiplexer) is left out, but what runs below it is still walked. */
const subtree = (node: ProcNode): number[] => [...node.children.flatMap(subtree), ...(isProtected(node) ? [] : [node.pid])];

/** The topmost heavy process of each tree in the group. */
export function heavyRoots(group: Pick<UsageGroup, "roots">): HeavyRoot[] {
  const out: HeavyRoot[] = [];

  const walk = (node: ProcNode) => {
    if (isHeavyProc(node)) {
      const pids = subtree(node);
      out.push({ pid: node.pid, label: node.label, procs: pids.length, pids });

      return;
    }

    node.children.forEach(walk);
  };

  group.roots.forEach(walk);

  return out;
}

export interface Machine {
  cores: number;
  memKb: number;
}

export interface ReclaimInput {
  groups: readonly UsageGroup[];
  machine: Machine;
  /** False when the sample had no earlier one to measure CPU against: only memory counts then. */
  cpuMeasured: boolean;
  config: ReclaimConfig;
  state: ReclaimState;
  now: number;
}

export interface ReclaimPlan {
  state: ReclaimState;
  hogs: Hog[];
}

/** One pass: each workspace's streaks, and the ones whose streak reached `samples` while a heavy tree is running. */
export function planReclaim(i: ReclaimInput): ReclaimPlan {
  const gap = i.now - i.state.at;

  // a call made right after another (a manual `apply`) is not another timed observation
  if (i.state.at > 0 && gap < MIN_GAP_MS) return { state: i.state, hogs: [] };

  // a streak from before the server stopped, or from a long gap, says nothing about now
  const previous = i.state.at > 0 && gap > MAX_GAP_MS ? {} : i.state.streaks;
  const streaks: Record<string, Streak> = {};
  const hogs: Hog[] = [];

  for (const group of i.groups) {
    // an orchestration tab, the session, the server and strays are not workspaces: nothing of theirs is ever ended here
    if (group.kind !== GroupKind.Workspace) continue;

    const cpuPercent = i.cpuMeasured ? group.cpuPercent / Math.max(1, i.machine.cores) : 0;
    const memPercent = i.machine.memKb > 0 ? (group.rssKb / i.machine.memKb) * 100 : 0;
    const before = previous[group.name] ?? { cpu: 0, mem: 0 };
    const streak = { cpu: cpuPercent > i.config.cpuPercent ? before.cpu + 1 : 0, mem: memPercent > i.config.memoryPercent ? before.mem + 1 : 0 };
    const reason = streak.cpu >= i.config.samples ? ReclaimReason.Cpu : streak.mem >= i.config.samples ? ReclaimReason.Memory : undefined;
    const roots = reason ? heavyRoots(group) : [];

    if (reason && roots.length) {
      hogs.push({ ws: group.name, reason, cpuPercent, memPercent, roots });
      // the next pass starts counting again
      continue;
    }

    if (streak.cpu || streak.mem) streaks[group.name] = streak;
  }

  return { state: { at: i.now, streaks }, hogs };
}

/** What the agent is told, as one line: what happened and what to do instead. */
export function reclaimMessage(h: Hog, samples: number, passSeconds: number): string {
  const what = h.reason === ReclaimReason.Cpu ? `${Math.round(h.cpuPercent)}% of the machine's CPU` : `${Math.round(h.memPercent)}% of the machine's memory`;
  const killed = h.roots.slice(0, 3).map((r) => r.label.slice(0, 80)).join("; ");

  return (
    `overbridge reclaimed this machine: this workspace alone held ${what} for ${samples * passSeconds}s, so overbridge force-stopped its build/test processes (${h.roots.reduce((n, r) => n + r.procs, 0)} processes: ${killed}). ` +
    "Do not rerun it locally. Push and use CI for the result (overbridge pr-checks), or ask the user with AskUserQuestion for permission to rerun it."
  );
}
