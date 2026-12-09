import { appendFileSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { ancestry, byPidOf, orphanProcs, workspacePids } from "./proc-tree";
import { metaDir, NAME_RE, root, wsDir } from "./paths";
import { listProcInfo, pidAlive, type ProcInfo } from "./proc";
import { tryReadState } from "./state";
import { holdsGenerated } from "./orphan";
import { errorMessage } from "./util";
import { isJsonString, parseJson } from "./json";
import { loadRootLayers } from "./project-config";

/** How often the server runs a reap pass. */
export const REAP_PASS_MS = 60_000;

/** How long a folder reap moved aside stays in `<meta>/reaped` before a pass deletes it. */
export const REAPED_KEEP_MS = 7 * 24 * 60 * 60 * 1000;

/** How long a process gets to exit on SIGTERM before SIGKILL. */
const TERM_GRACE_MS = 3_000;

/** What one pass found and stopped. */
export interface ReapReport {
  orphans: { ws: string; pids: number[] }[];
  /** Folders of gone workspaces that only those processes kept re-creating, moved to `<meta>/reaped` once they stopped. */
  husks: string[];
  /** Husks that could not be moved, with why; the next pass tries again. */
  failed: { ws: string; error: string }[];
}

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

/** One pass: kill processes left by gone workspaces. */
export function reap(deps: ReapDeps): ReapReport | undefined {
  const procs = deps.procs();

  if (!procs) {
    return undefined;
  }

  const keep = new Set(ancestry(byPidOf(procs), deps.self).map((p) => p.pid));
  const known = deps.known();
  const orphans = known ? orphanProcs({ procs, root: deps.root, known, holdsWorkspace: deps.holdsWorkspace, keep }) : [];

  if (!deps.dryRun) {
    deps.kill(orphans.flatMap((o) => o.pids));
  }

  const retries = known ? deps.pending().filter((ws) => !known.has(ws)) : [];

  // OVERBRIDGE_NAME comes from a process's environment, so a name that is not a workspace name never reaches a path
  const candidates = [...new Set([...orphans.map((o) => o.ws), ...retries])].filter((ws) => NAME_RE.test(ws) && deps.folderExists(ws) && !deps.holdsWorkspace(ws));

  if (deps.dryRun) {
    return { orphans, husks: candidates, failed: [] };
  }

  const moved = candidates.map((ws) => {
    try {
      deps.removeFolder(ws);

      return { ws };
    } catch (e) {
      return { ws, error: errorMessage(e) };
    }
  });

  deps.prune();
  const failed = moved.flatMap((m) => (m.error === undefined ? [] : [{ ws: m.ws, error: m.error }]));
  deps.setPending(failed.map((f) => f.ws));

  return { orphans, husks: moved.flatMap((m) => (m.error === undefined ? [m.ws] : [])), failed };
}

/**
 * Whether `dir` holds a workspace: overbridge's generated folders, or a child with a `.git` (a worktree). This reads no
 * bare repo, unlike `isOrphan`, so a pass stays cheap. A folder it cannot read counts as holding one.
 */
export function holdsWorkspace(dir: string): boolean {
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
export function moveAside(ws: string, nowMs = Date.now()) {
  mkdirSync(reapedDir(), { recursive: true });
  renameSync(wsDir(ws), join(reapedDir(), `${ws}-${nowMs}`));
}

/** Delete the folders `moveAside` moved more than `REAPED_KEEP_MS` ago; one that cannot be deleted waits for the next pass. */
export function pruneReaped(nowMs = Date.now()) {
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
export function terminate(pids: readonly number[], graceMs = TERM_GRACE_MS) {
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

export function defaultReapDeps(o: { dryRun?: boolean; procs?: () => ProcInfo[] | undefined } = {}): ReapDeps {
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

/** One line per thing a pass stopped, in `reap.log`, so a process that vanished shows who ended it. */
function record(report: ReapReport) {
  const lines = [
    ...report.orphans.map((o) => `gone workspace ${o.ws} pids=${o.pids.join(",")}`),
    ...report.husks.map((ws) => `moved the folder of gone workspace ${ws} to ${reapedDir()}`),
    ...report.failed.map((f) => `could not move the folder of gone workspace ${f.ws}: ${f.error}`),
  ];

  try {
    lines.forEach((l) => appendFileSync(join(metaDir(), "reap.log"), `${new Date().toISOString()} ${l}\n`));
  } catch {
    // diagnostics only
  }
}

export function formatReap(report: ReapReport, dryRun: boolean): string {
  const verb = dryRun ? "would kill" : "killed";

  const lines = [
    ...report.orphans.map((o) => `${verb} ${o.pids.length} process${o.pids.length === 1 ? "" : "es"} of gone workspace ${o.ws} (${o.pids.join(", ")})`),
    ...report.husks.map((ws) => `${dryRun ? "would move" : "moved"} the folder of gone workspace ${ws}, which held no workspace, to ${reapedDir()}`),
    ...report.failed.map((f) => `could not move the folder of gone workspace ${f.ws}: ${f.error}`),
  ];

  return lines.length ? lines.join("\n") : "nothing to reap";
}

/** `overbridge reap [--dry-run]`: kill processes of gone workspaces. `procs` is a list the caller already read, so a tick of passes scans once. */
export function reapCommand(args: readonly string[], procs?: () => ProcInfo[] | undefined): number {
  const unknown = args.filter((a) => a !== "--dry-run");

  // this command kills processes, so a typo or --help must not run it
  if (unknown.length) {
    console.error(`overbridge reap: unknown argument ${unknown.join(" ")}. Usage: overbridge reap [--dry-run]`);

    return 2;
  }

  const dryRun = args.includes("--dry-run");

  if (!dryRun && !loadRootLayers().reap) {
    console.log("reap is off (reap: false in the root config.yml)");

    return 0;
  }

  const report = reap(defaultReapDeps({ dryRun, procs }));

  if (!report) {
    throw new Error("overbridge reap: could not list processes (ps failed or timed out); nothing was stopped");
  }

  if (!dryRun) {
    record(report);
    // a hook killed at its timeout between write and rename leaves its temp file behind
    sweepDeadTmp(join(metaDir(), "agent"));
  }

  console.log(formatReap(report, dryRun));

  return 0;
}


const TMP_PID_RE = /\.(\d+)\.tmp$/;

export const TMP_GRACE_MS = 60_000;

export interface TmpFile {
  name: string;
  mtimeMs: number;
}

export const deadTmpFiles = (files: readonly TmpFile[], alive: (pid: number) => boolean, nowMs: number): string[] =>
  files.flatMap((f) => {
    const m = TMP_PID_RE.exec(f.name);

    return m !== null && nowMs - f.mtimeMs >= TMP_GRACE_MS && !alive(Number(m[1])) ? [f.name] : [];
  });

const tmpFilesIn = (dir: string): TmpFile[] =>
  readdirSync(dir)
    .filter((name) => TMP_PID_RE.test(name))
    .flatMap((name) => {
      try {
        return [{ name, mtimeMs: statSync(join(dir, name)).mtimeMs }];
      } catch {
        return [];
      }
    });

export function sweepDeadTmp(dir: string, alive: (pid: number) => boolean = pidAlive, nowMs = Date.now()): string[] {
  try {
    const dead = deadTmpFiles(tmpFilesIn(dir), alive, nowMs);
    dead.forEach((name) => rmSync(join(dir, name), { force: true }));

    return dead;
  } catch {
    return [];
  }
}

/** Kill the processes of gone workspaces before `overbridge up` starts or attaches. */
export function reapForUp() {
  if (!loadRootLayers().reap) {
    return;
  }

  const report = reap(defaultReapDeps());

  if (report?.orphans.length || report?.husks.length || report?.failed.length) {
    record(report);
    console.log(formatReap(report, false));
  }
}
