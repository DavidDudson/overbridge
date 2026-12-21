import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { ancestry, byPidOf, workspacePids } from "./proc-tree";
import { metaDir, root, wsDir } from "./paths";
import { listProcInfo, pidAlive, type ProcInfo } from "./proc";
import { tryReadState } from "./state";
import { holdsGenerated } from "./orphan";
import { isJsonString, parseJson } from "./json";

/** How long a folder reap moved aside stays in `<meta>/reaped` before a pass deletes it. */
const REAPED_KEEP_MS = 7 * 24 * 60 * 60 * 1000;

/** How long a process gets to exit on SIGTERM before SIGKILL. */
const TERM_GRACE_MS = 3_000;

export interface ReapDeps {
  procs: () => ProcInfo[] | undefined;
  root: string;
  /** Every workspace state lists; undefined when state cannot be read, which leaves orphans alone. */
  known: () => ReadonlySet<string> | undefined;
  /** Whether the folder still holds a workspace: a worktree, or overbridge's generated `.claude` or `.agents`. */
  holdsWorkspace: (ws: string) => boolean;
  folderExists: (ws: string) => boolean;
  removeFolder: (ws: string) => void;
  /** Delete folders moved aside more than `REAPED_KEEP_MS` ago. */
  prune: () => void;
  /** Folders an earlier pass could not move; their processes are gone, so only this list brings them back. */
  pending: () => readonly string[];
  setPending: (ws: readonly string[]) => void;
  kill: (pids: readonly number[]) => void;
  self: number;
  dryRun: boolean;
}

/**
 * Whether `dir` holds a workspace: overbridge's generated folders, or a child with a `.git` (a worktree). This reads no
 * bare repo, unlike `isOrphan`, so a pass stays cheap. A folder it cannot read counts as holding one.
 */
function holdsWorkspace(dir: string): boolean {
  if (holdsGenerated(dir)) {
    return true;
  }

  try {
    return readdirSync(dir).some((entry) => present(join(dir, entry, ".git")));
  } catch (e) {
    // SAFETY: node:fs throws only system errors, which carry a code
    return !isMissing(e as NodeJS.ErrnoException);
  }
}

const isMissing = (e: NodeJS.ErrnoException) => ["ENOENT", "ENOTDIR"].includes(e.code ?? "");

/** Whether `path` exists; one that cannot be checked (EACCES) counts as there, unlike `existsSync`. */
function present(path: string): boolean {
  try {
    statSync(path);

    return true;
  } catch (e) {
    // SAFETY: node:fs throws only system errors, which carry a code
    return !isMissing(e as NodeJS.ErrnoException);
  }
}

const pendingPath = () => join(metaDir(), "reap-pending.json");

function readPending(): string[] {
  try {
    const value = parseJson(readFileSync(pendingPath(), "utf8"));

    return Array.isArray(value) ? value.filter(isJsonString) : [];
  } catch {
    return [];
  }
}

function writePending(ws: readonly string[]) {
  if (ws.length || existsSync(pendingPath())) {
    writeFileSync(pendingPath(), JSON.stringify(ws) + "\n");
  }
}

const reapedDir = () => join(metaDir(), "reaped");

/** Move a husk into `<meta>/reaped`, so a wrong call can be undone for `REAPED_KEEP_MS`. */
function moveAside(ws: string, nowMs = Date.now()) {
  mkdirSync(reapedDir(), { recursive: true });
  renameSync(wsDir(ws), join(reapedDir(), `${ws}-${nowMs}`));
}

/** Delete the folders `moveAside` moved more than `REAPED_KEEP_MS` ago; one that cannot be deleted waits for the next pass. */
function pruneReaped(nowMs = Date.now()) {
  const entries = existsSync(reapedDir()) ? readdirSync(reapedDir()) : [];

  entries
    .filter((entry) => nowMs - Number(entry.slice(entry.lastIndexOf("-") + 1)) > REAPED_KEEP_MS)
    .forEach((entry) => {
      try {
        rmSync(join(reapedDir(), entry), { recursive: true, force: true });
      } catch {
        // retried on the next pass
      }
    });
}

/**
 * Stop every process of `ws` (an app, a dev server, a daemon its agent started) apart from the caller and its
 * ancestors, so nothing writes into the worktree while it is removed. Returns the pids it stopped, or undefined when
 * the process list could not be read.
 */
export function stopWorkspaceProcs(ws: string, deps: Pick<ReapDeps, "procs" | "root" | "kill" | "self"> = defaultReapDeps()): number[] | undefined {
  const procs = deps.procs();

  if (!procs) {
    return undefined;
  }

  const keep = new Set(ancestry(byPidOf(procs), deps.self).map((p) => p.pid));
  const pids = workspacePids({ procs, root: deps.root, ws, keep });

  if (pids.length) {
    deps.kill(pids);
  }

  return pids;
}

/** SIGTERM, then SIGKILL whatever is left after the grace. */
function terminate(pids: readonly number[], graceMs = TERM_GRACE_MS) {
  const signal = (pid: number, sig: NodeJS.Signals) => {
    try {
      process.kill(pid, sig);
    } catch {
      // gone already, or not ours
    }
  };

  pids.forEach((pid) => signal(pid, "SIGTERM"));
  const end = Date.now() + graceMs;

  while (Date.now() < end && pids.some(pidAlive)) {
    Bun.sleepSync(100);
  }

  pids.filter(pidAlive).forEach((pid) => signal(pid, "SIGKILL"));
}

function defaultReapDeps(o: { dryRun?: boolean; procs?: () => ProcInfo[] | undefined } = {}): ReapDeps {
  const rootDir = root();

  return {
    procs: o.procs ?? (() => listProcInfo()),
    root: rootDir,
    known: () => {
      const read = tryReadState();

      return read.fault ? undefined : new Set(Object.keys(read.state.workspaces));
    },
    holdsWorkspace: (ws) => holdsWorkspace(join(rootDir, ws)),
    folderExists: (ws) => existsSync(join(rootDir, ws)),
    removeFolder: (ws) => moveAside(ws),
    prune: () => pruneReaped(),
    pending: readPending,
    setPending: writePending,
    kill: (pids) => terminate(pids),
    self: process.pid,
    dryRun: o.dryRun ?? false,
  };
}
