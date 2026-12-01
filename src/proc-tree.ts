import { basename } from "node:path";
import { MuxKind } from "./mux";
import type { ProcInfo } from "./proc";
import { WORKSPACE_ENV } from "./cpu-priority";

/**
 * Pure reads over a process list: which multiplexer session hosts a process, which workspace it belongs to, and which
 * sessions are strays (still running overbridge panes that the live session no longer reaches).
 */

/** The variable every overbridge pane and agent starts with. */
export const ROOT_ENV = "OVERBRIDGE_ROOT";


/** A multiplexer server: the process every pane of its session descends from. */
export interface MuxHost {
  pid: number;
  kind: MuxKind;
  /** The session it serves, when its command line names one. */
  session?: string;
  /** The executable the server runs, as its command line gives it. */
  exe: string;
  elapsedSeconds: number;
}

const ZELLIJ_SERVER = /\s--server\s+(\S+)/;
const TMUX_SESSION = /(?:attach-session|new-session|attach|new)\b[^;]*?\s-[ts]\s+=?([^\s;]+)/;

const exeOf = (command: string) => command.split(" ")[0] ?? "";

/** The process as a multiplexer server, or undefined when it is not one. A tmux server is the daemon, a child of init. */
export function muxHostOf(p: ProcInfo): MuxHost | undefined {
  if (p.comm === "zellij") {
    const m = ZELLIJ_SERVER.exec(p.command);

    return m ? { pid: p.pid, kind: MuxKind.Zellij, session: basename(m[1]!), exe: exeOf(p.command), elapsedSeconds: p.elapsedSeconds } : undefined;
  }

  if (p.comm === "tmux" && p.ppid === 1) {
    const host: MuxHost = { pid: p.pid, kind: MuxKind.Tmux, exe: exeOf(p.command), elapsedSeconds: p.elapsedSeconds };
    const session = TMUX_SESSION.exec(p.command)?.[1];

    if (session) {
      host.session = session;
    }

    return host;
  }

  return undefined;
}

export const byPidOf = (procs: readonly ProcInfo[]): ReadonlyMap<number, ProcInfo> => new Map(procs.map((p) => [p.pid, p]));

/** `pid` and every ancestor, nearest first; stops at a loop or a missing parent. */
export function ancestry(byPid: ReadonlyMap<number, ProcInfo>, pid: number): ProcInfo[] {
  const out: ProcInfo[] = [];
  const seen = new Set<number>();
  let cur = byPid.get(pid);

  while (cur && !seen.has(cur.pid)) {
    out.push(cur);
    seen.add(cur.pid);
    cur = byPid.get(cur.ppid);
  }

  return out;
}

/** The multiplexer server `pid` runs under, if any. */
export const hostOf = (byPid: ReadonlyMap<number, ProcInfo>, pid: number): MuxHost | undefined =>
  ancestry(byPid, pid).flatMap((p) => muxHostOf(p) ?? [])[0];

/** Whether the process belongs to the workspaces root `root`: it started with `OVERBRIDGE_ROOT` set to it. */
export const inRoot = (p: ProcInfo, root: string) => p.env[ROOT_ENV] === root;

/**
 * The start of an overbridge command line: the `overbridge` program, or `cli.ts` run by one interpreter word. Anchored,
 * so a script that only mentions overbridge in its text names no workspace.
 */
const OVERBRIDGE_ARGV = String.raw`^(?:\S+\s+)?\S*(?:cli\.ts|overbridge)\s+`;

/** A pane command naming its workspace: `sidebar --ws X`, `top --ws X`, `diff --ws X`, `frame-edge ... --ws X`. */
const PANE_WS = new RegExp(OVERBRIDGE_ARGV + String.raw`(?:sidebar|top|diff|frame-edge)\b.*?\s--ws\s+(\S+)`);

/** The supervisor a workspace's agent runs under: `claude <ws> ...`. */
const AGENT_WS = new RegExp(OVERBRIDGE_ARGV + String.raw`claude\s+([^\s-]\S*)`);

/** The workspace a process names for itself: one it set in `OVERBRIDGE_NAME` (not inherited), or one its pane command names. */
function ownWorkspace(p: ProcInfo, parent: ProcInfo | undefined): string | undefined {
  const name = p.env[WORKSPACE_ENV];

  if (name !== undefined && name !== parent?.env[WORKSPACE_ENV]) {
    return name;
  }

  return PANE_WS.exec(p.command)?.[1] ?? AGENT_WS.exec(p.command)?.[1];
}

/**
 * Each process's workspace: the nearest ancestor-or-self that names one, stopping at a multiplexer server. An empty
 * `OVERBRIDGE_NAME` (the server, an orchestration agent) names none and stops the walk.
 */
export function workspaceOwners(procs: readonly ProcInfo[]): Map<number, string> {
  const byPid = byPidOf(procs);

  const ownerOf = (pid: number): string | undefined => {
    // early exit: the nearest process that names a workspace, or a multiplexer server, ends the walk
    for (const a of ancestry(byPid, pid)) {
      if (muxHostOf(a)) {
        return undefined;
      }

      const ws = ownWorkspace(a, byPid.get(a.ppid));

      if (ws !== undefined) {
        return ws || undefined;
      }
    }

    return undefined;
  };

  return new Map(procs.flatMap((p) => {
    const ws = ownerOf(p.pid);

    return ws ? [[p.pid, ws] as const] : [];
  }));
}

/** Input to `strayHosts`. */
export interface StrayInput {
  procs: readonly ProcInfo[];
  root: string;
  session: string;
  /** The multiplexer the live session runs in. */
  liveKind: MuxKind;
  /** Whether the live multiplexer reaches its session; when it does not, every same-kind server of that name is a stray. Undefined: unknown. */
  liveReachable: boolean | undefined;
  /** Whether a server runs the executable of the CLI on PATH; without it, no same-kind server is a stray. */
  isLiveExe?: (exe: string) => boolean;
}

/**
 * Multiplexer servers of `session` that run panes of `root` but are not the live session: one of the other kind (the
 * session moved from zellij to tmux or back), or a zellij server of the same name that another zellij build started (an
 * upgrade changed zellij's socket folder, so its CLI no longer sees the old one). Their panes keep agents, sidebars and
 * polls running unseen. When the live server cannot be told apart from the others, no same-kind server is a stray.
 */
export function strayHosts(input: StrayInput): MuxHost[] {
  const byPid = byPidOf(input.procs);

  const hostsInRoot = new Map(input.procs.flatMap((p) => {
    if (!inRoot(p, input.root)) {
      return [];
    }

    const host = hostOf(byPid, p.pid);

    return host && host.session === input.session ? [[host.pid, host] as const] : [];
  }));

  const hosts = [...hostsInRoot.values()];
  const isLiveExe = input.isLiveExe;
  const liveExe = isLiveExe ? hosts.filter((h) => h.kind === input.liveKind && isLiveExe(h.exe)) : [];

  return hosts.filter((h) => {
    if (h.kind !== input.liveKind) {
      return true;
    }

    // tmux keeps every session in one server, so only zellij can leave a second server for the same name behind
    if (h.kind !== MuxKind.Zellij) {
      return false;
    }

    if (input.liveReachable === false) {
      return true;
    }

    // the CLI reaches the one server its own build started; with no single such server, which one it reaches is unknown
    return input.liveReachable === true && liveExe.length === 1 && h.pid !== liveExe[0]!.pid;
  });
}

/** The live session's server: a server of `session` running this root's panes that `strayHosts` does not call a stray. */
export function liveHostOf(input: StrayInput): MuxHost | undefined {
  const strays = new Set(strayHosts(input).map((h) => h.pid));
  const byPid = byPidOf(input.procs);

  return input.procs
    .flatMap((p) => (inRoot(p, input.root) ? [hostOf(byPid, p.pid)] : []))
    .find((h): h is MuxHost => h !== undefined && h.session === input.session && h.kind === input.liveKind && !strays.has(h.pid));
}

/** Input to `orphanProcs`. */
export interface OrphanInput {
  procs: readonly ProcInfo[];
  /** Only processes of this root count: a test run or a second root has workspaces this state does not list. */
  root: string;
  /** Every workspace state lists, removing and iceboxed ones too. */
  known: ReadonlySet<string>;
  /** Whether the workspace's folder is still there; a folder with no state entry is an orphan for `overbridge cleanup`, not a process to kill. */
  folderExists: (ws: string) => boolean;
  /** Never killed: the caller and its ancestors. */
  keep: ReadonlySet<number>;
}

/**
 * Processes left by workspaces that are gone (no state entry, no folder): daemons a workspace's agent started (an nx
 * daemon, a language server) that outlived its tab, or panes of a stray session. Orchestration tabs never count.
 */
export function orphanProcs(input: OrphanInput): { ws: string; pids: number[] }[] {
  const owners = workspaceOwners(input.procs);
  const gone = (ws: string) => !ws.startsWith("@") && !input.known.has(ws) && !input.folderExists(ws);

  const byWs = Map.groupBy(input.procs.filter((p) => inRoot(p, input.root) && !input.keep.has(p.pid)).flatMap((p) => {
    const ws = owners.get(p.pid);

    return ws && gone(ws) ? [{ ws, pid: p.pid }] : [];
  }), (e) => e.ws);

  return [...byWs].map(([ws, list]) => ({ ws, pids: list.map((e) => e.pid) })).toSorted((a, b) => a.ws.localeCompare(b.ws));
}

