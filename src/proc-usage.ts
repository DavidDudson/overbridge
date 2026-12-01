import { MuxKind } from "./mux";
import { ancestry, byPidOf, inRoot, muxHostOf, workspaceOwners } from "./proc-tree";
import type { ProcInfo } from "./proc";

/**
 * The usage view's model: every process of a workspaces root grouped by what it belongs to (a workspace, an
 * orchestration tab, the session's shared panes, the server, a stray session, a gone workspace), with CPU and memory
 * totals and the process tree under each. Pure.
 */

/** What a group of processes belongs to. */
export const GroupKind = {
  Workspace: "workspace",
  Orchestration: "orchestration",
  Session: "session",
  Server: "server",
  Stray: "stray",
  Gone: "gone",
} as const;

export type GroupKind = (typeof GroupKind)[keyof typeof GroupKind];

/** A running subagent, shown under its workspace's agent. */
export interface SubagentNode {
  id: string;
  type: string;
  startedMs: number;
}

/** One process and the processes it started. */
export interface ProcNode {
  pid: number;
  comm: string;
  /** The command line, shortened for a terminal row. */
  label: string;
  cpuPercent: number;
  rssKb: number;
  elapsedSeconds: number;
  children: ProcNode[];
}

export interface UsageGroup {
  name: string;
  kind: GroupKind;
  cpuPercent: number;
  rssKb: number;
  procs: number;
  roots: ProcNode[];
  subagents: SubagentNode[];
}

export interface UsageSnapshot {
  at: number;
  groups: UsageGroup[];
  /** Every sampled process's CPU seconds, so the next sample can turn the difference into a CPU share. */
  cpuSeconds: Record<string, number>;
}

export interface UsageInput {
  procs: readonly ProcInfo[];
  root: string;
  serverPid: number | undefined;
  /** The multiplexer server the live session runs in; another server running this root's panes is a stray. */
  liveHost: number | undefined;
  /** Every workspace state lists. */
  known: ReadonlySet<string>;
  subagents: (ws: string) => SubagentNode[];
  /** The last snapshot, for CPU shares from the CPU seconds used since. */
  previous?: UsageSnapshot;
  now: number;
}

/** The longest command a row keeps. */
const LABEL_MAX = 160;

/** A command line shortened for a row: a long executable path becomes its name. */
export function shortLabel(command: string): string {
  const [exe = "", ...args] = command.split(" ");
  const name = exe.includes("/") ? exe.slice(exe.lastIndexOf("/") + 1) : exe;
  const text = [name, ...args].join(" ").replace(/\S*\/node_modules\/\S*\/([^/\s]+)/g, "$1");

  return text.length > LABEL_MAX ? `${text.slice(0, LABEL_MAX - 1)}…` : text;
}

/**
 * The CPU share each process used since `previous`: the CPU seconds it gained over the wall time. A process that was
 * not in `previous` (or a first sample) keeps the share `ps` reported.
 */
export function cpuShares(procs: readonly ProcInfo[], previous: UsageSnapshot | undefined, now: number): Map<number, number> {
  const wallSeconds = previous ? (now - previous.at) / 1000 : 0;

  return new Map(procs.map((p) => {
    const before = previous?.cpuSeconds[String(p.pid)];
    const fresh = before !== undefined && wallSeconds > 0 && p.cpuSeconds >= before;

    return [p.pid, fresh ? ((p.cpuSeconds - before) / wallSeconds) * 100 : p.cpuPercent] as const;
  }));
}

/** Which group a process is in, by the first rule that matches: stray session, workspace, server, live session. */
function groupOf(p: ProcInfo, chain: readonly ProcInfo[], ctx: { owners: ReadonlyMap<number, string>; input: UsageInput }): { name: string; kind: GroupKind } | undefined {
  const hostAt = chain.findIndex((a) => muxHostOf(a) !== undefined);
  const host = hostAt < 0 ? undefined : muxHostOf(chain[hostAt]!);
  // a pane of this root, or the server itself; another program in the same tmux server is not ours
  const ours = hostAt === 0 || chain.slice(0, hostAt < 0 ? chain.length : hostAt).some((a) => inRoot(a, ctx.input.root));

  if (host && ctx.input.liveHost !== undefined && host.pid !== ctx.input.liveHost && ours) {
    return { name: `stray ${host.kind} ${host.session ?? "?"} (${host.pid})`, kind: GroupKind.Stray };
  }

  const ws = ctx.owners.get(p.pid);

  if (ws !== undefined && ours) {
    if (ws.startsWith("@")) {
      return { name: ws, kind: GroupKind.Orchestration };
    }

    return { name: ws, kind: ctx.input.known.has(ws) ? GroupKind.Workspace : GroupKind.Gone };
  }

  if (ctx.input.serverPid !== undefined && chain.some((a) => a.pid === ctx.input.serverPid)) {
    return { name: "server", kind: GroupKind.Server };
  }

  if (ours && host && host.pid === ctx.input.liveHost) {
    return { name: `session ${host.kind === MuxKind.Tmux ? "tmux" : "zellij"}`, kind: GroupKind.Session };
  }

  return undefined;
}

const KIND_ORDER: readonly GroupKind[] = [GroupKind.Stray, GroupKind.Gone, GroupKind.Workspace, GroupKind.Orchestration, GroupKind.Session, GroupKind.Server];

/** The usage snapshot: groups by kind (strays and gone workspaces first, as they need action), then by CPU. */
export function usageSnapshot(input: UsageInput): UsageSnapshot {
  const byPid = byPidOf(input.procs);
  const owners = workspaceOwners(input.procs);
  const shares = cpuShares(input.procs, input.previous, input.now);

  const placed = input.procs.flatMap((p) => {
    const group = groupOf(p, ancestry(byPid, p.pid), { owners, input });

    return group ? [{ p, group }] : [];
  });

  const nodeOf = (p: ProcInfo, members: ReadonlySet<number>, kids: ReadonlyMap<number, ProcInfo[]>): ProcNode => ({
    pid: p.pid,
    comm: p.comm,
    label: shortLabel(p.command),
    cpuPercent: shares.get(p.pid) ?? 0,
    rssKb: p.rssKb,
    elapsedSeconds: p.elapsedSeconds,
    children: (kids.get(p.pid) ?? []).filter((c) => members.has(c.pid)).map((c) => nodeOf(c, members, kids)),
  });

  const groups = [...Map.groupBy(placed, (e) => `${e.group.kind}\0${e.group.name}`).values()].map((list) => {
    const { name, kind } = list[0]!.group;
    const procs = list.map((e) => e.p);
    const members = new Set(procs.map((p) => p.pid));
    const kids = Map.groupBy(procs, (p) => p.ppid);
    const roots = procs.filter((p) => !members.has(p.ppid)).map((p) => nodeOf(p, members, kids));

    return {
      name,
      kind,
      cpuPercent: procs.reduce((t, p) => t + (shares.get(p.pid) ?? 0), 0),
      rssKb: procs.reduce((t, p) => t + p.rssKb, 0),
      procs: procs.length,
      roots,
      subagents: kind === GroupKind.Workspace ? input.subagents(name) : [],
    };
  });

  return {
    at: input.now,
    groups: groups.toSorted((a, b) => KIND_ORDER.indexOf(a.kind) - KIND_ORDER.indexOf(b.kind) || b.cpuPercent - a.cpuPercent || a.name.localeCompare(b.name)),
    cpuSeconds: Object.fromEntries(input.procs.map((p) => [String(p.pid), p.cpuSeconds])),
  };
}

/** One workspace's totals, for its pane titles. */
export interface WorkspaceUsage {
  cpuPercent: number;
  rssKb: number;
  procs: number;
  subagents: number;
}

/** The totals of the group named `ws`, or undefined when the snapshot has none. */
export function usageOf(snapshot: UsageSnapshot | undefined, ws: string): WorkspaceUsage | undefined {
  const g = snapshot?.groups.find((x) => x.name === ws && (x.kind === GroupKind.Workspace || x.kind === GroupKind.Orchestration));

  return g && { cpuPercent: g.cpuPercent, rssKb: g.rssKb, procs: g.procs, subagents: g.subagents.length };
}

/** `1.2G`, `340M`, `12K` for a size in kB. */
export function formatKb(kb: number): string {
  if (kb >= 1024 * 1024) {
    return `${(kb / 1024 / 1024).toFixed(1)}G`;
  }

  return kb >= 1024 ? `${Math.round(kb / 1024)}M` : `${Math.round(kb)}K`;
}

/** `12%` or `0.4%` for a CPU share. */
export const formatCpu = (percent: number): string => (percent >= 10 ? `${Math.round(percent)}%` : `${percent.toFixed(1)}%`);
