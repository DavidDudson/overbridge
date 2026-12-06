import type { ProcInfo } from "./proc";
import { workspaceOwners } from "./proc-tree";

export interface PsRow {
  pid: number;
  ppid: number;
  ws: string;
  cpuSeconds: number;
  rssMb: number;
  ageSeconds: number;
  command: string;
}

const MAX_COMMAND = 160;

/**
 * The processes of workspaces under `root`, one row each. `scope` limits it to one workspace (an agent sees its own only,
 * since another workspace's command lines are not its business); undefined lists every workspace (the orchestrator).
 */
export function psRows(procs: readonly ProcInfo[], root: string, scope?: string): PsRow[] {
  const owners = workspaceOwners(procs);

  return procs
    .flatMap((p) => {
      const ws = owners.get(p.pid);

      if (ws === undefined || (scope !== undefined && ws !== scope) || p.env.OVERBRIDGE_ROOT !== root) return [];

      return [{ pid: p.pid, ppid: p.ppid, ws, cpuSeconds: Math.round(p.cpuSeconds), rssMb: Math.round(p.rssKb / 1024), ageSeconds: p.elapsedSeconds, command: p.command.slice(0, MAX_COMMAND) }];
    })
    .sort((a, b) => a.ws.localeCompare(b.ws) || a.pid - b.pid);
}

export const ageText = (s: number): string => (s >= 3600 ? `${Math.floor(s / 3600)}h${Math.floor((s % 3600) / 60)}m` : s >= 60 ? `${Math.floor(s / 60)}m` : `${s}s`);

export const psTable = (rows: readonly PsRow[]): string[][] => rows.map((r) => [String(r.pid), String(r.ppid), r.ws, String(r.cpuSeconds), `${r.rssMb}M`, ageText(r.ageSeconds), r.command]);

export interface WorktreeRow {
  repo: string;
  path: string;
  branch?: string;
  head?: string;
  detached: boolean;
  locked: boolean;
  prunable: boolean;
}

/** `git worktree list --porcelain` for one repo. */
export function parseWorktrees(repo: string, text: string): WorktreeRow[] {
  const rows: WorktreeRow[] = [];

  for (const block of text.split(/\n\n+/)) {
    const lines = block.split("\n").filter(Boolean);
    const path = lines.find((l) => l.startsWith("worktree "))?.slice(9);

    if (path === undefined || lines.includes("bare")) continue;

    const branch = lines.find((l) => l.startsWith("branch "))?.slice(7).replace(/^refs\/heads\//, "");

    rows.push({
      repo,
      path,
      branch,
      head: lines.find((l) => l.startsWith("HEAD "))?.slice(5, 12),
      detached: lines.includes("detached"),
      locked: lines.some((l) => l === "locked" || l.startsWith("locked ")),
      prunable: lines.some((l) => l === "prunable" || l.startsWith("prunable ")),
    });
  }

  return rows;
}

/** A workspace sees the worktrees under its own folder; undefined `wsFolder` lists all. */
export const worktreesFor = (rows: readonly WorktreeRow[], wsFolder?: string): WorktreeRow[] =>
  wsFolder === undefined ? [...rows] : rows.filter((r) => r.path === wsFolder || r.path.startsWith(wsFolder + "/"));

export const worktreeTable = (rows: readonly WorktreeRow[]): string[][] =>
  rows.map((r) => [r.repo, r.path, r.branch ?? (r.detached ? "(detached)" : ""), r.head ?? "", [r.locked ? "locked" : "", r.prunable ? "prunable" : ""].filter(Boolean).join(",")]);
