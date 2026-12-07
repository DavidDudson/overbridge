import { existsSync, lstatSync, readFileSync, unlinkSync } from "node:fs";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { audit, type Refuse, refuser } from "./audit";
import { AuditAction } from "./history";
import { barePath, isInside, realPath, UNRESOLVABLE, worktreePath, wsDir } from "./paths";
import { listProcInfo, type ProcInfo } from "./proc";
import { getWorkspace, readState } from "./state";
import { fail } from "./util";

/**
 * `overbridge repo unlock <repo>`: clear a stale `index.lock` left in the shared bare repo by a git that died.
 * The only file it can remove is `index.lock` in the git dir of the worktree this workspace claims; it takes no path,
 * the file is older than a minute and no git process is using that worktree. Every run is in the workspace's history.
 */

export const LOCK_NAME = "index.lock";

/** A lock younger than this may belong to a git that is still starting. */
export const LOCK_MIN_AGE_MS = 60_000;

/** The variables that point a git process at a git dir, index or work tree. */
export const GIT_ENV_NAMES = ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE", "GIT_COMMON_DIR"] as const;

/** Command-line options that name a git dir or work tree, as `--opt value` or `--opt=value`. */
const GIT_PATH_OPTIONS = ["-C", "--git-dir", "--work-tree"];

/** Characters of a holder's command line shown in a refusal. */
const COMMAND_PREVIEW_CHARS = 60;

export interface LockFacts {
  /** The git dir of the worktree (`<bare>/worktrees/<name>`) and the worktree itself, both with symlinks resolved. */
  gitdir: string;
  worktree: string;
  /** The lock as `lstat` saw it, or undefined when there is none. */
  lock?: { regularFile: boolean; mtimeMs: number };
  now: number;
  /** Undefined when the process list could not be read. */
  procs: ProcInfo[] | undefined;
}

const isGit = (p: ProcInfo): boolean => p.comm === "git" || p.comm.startsWith("git-") || basename(p.command.split(" ")[0] ?? "") === "git";

/** The paths a git process was pointed at: its GIT_* variables and its `-C`, `--git-dir` and `--work-tree` arguments. */
function namedPaths(p: ProcInfo): string[] {
  const fromEnv = GIT_ENV_NAMES.flatMap((n) => (p.env[n] ? [p.env[n]!] : []));
  const words = p.command.split(" ");

  const fromArgs = words.flatMap((w, i) => {
    const eq = GIT_PATH_OPTIONS.find((o) => o !== "-C" && w.startsWith(`${o}=`));

    if (eq) return [w.slice(eq.length + 1)];

    return GIT_PATH_OPTIONS.includes(w) && words[i + 1] ? [words[i + 1]!] : [];
  });

  return [...fromEnv, ...fromArgs];
}

/**
 * The processes that may hold the lock: a git process working in the worktree or git dir (its cwd, its command line, its GIT_* variables),
 * or a git process whose cwd could not be read (fail closed), or any process whose GIT_* variables point at them. A relative path is
 * read from the process's own cwd, and one that cannot be placed counts as inside.
 */
export function holdersOf(procs: readonly ProcInfo[], gitdir: string, worktree: string): ProcInfo[] {
  const inScope = (path: string) => [resolve(path), realPath(path)].some((p) => p !== UNRESOLVABLE && (isInside(p, gitdir) || isInside(p, worktree)));

  return procs.filter((p) => {
    const git = isGit(p);

    for (const named of namedPaths(p)) {
      if (!isAbsolute(named) && p.cwd === undefined) return true;

      if (inScope(isAbsolute(named) ? named : resolve(p.cwd!, named))) return true;
    }

    if (!git) return false;

    return p.cwd === undefined || inScope(p.cwd) || p.command.includes(gitdir) || p.command.includes(worktree);
  });
}

/** Why the lock may not be removed, or undefined when it may. Pure. */
export function unlockRefusal(f: LockFacts): string | undefined {
  const where = join(f.gitdir, LOCK_NAME);

  if (!f.lock) return `there is no ${where}; nothing to clear`;

  if (!f.lock.regularFile) return `${where} is not a plain file; clear it by hand`;

  const age = f.now - f.lock.mtimeMs;

  if (age < LOCK_MIN_AGE_MS) return `${where} is only ${Math.max(0, Math.round(age / 1000))}s old; a git may still be running. Wait until it is ${LOCK_MIN_AGE_MS / 1000}s old`;

  if (!f.procs) return "could not read the process list, so cannot tell whether git is running; nothing was removed";

  const holders = holdersOf(f.procs, f.gitdir, f.worktree);

  if (holders.length) return `git is running in this worktree (${holders.map((p) => `pid ${p.pid} ${p.command.slice(0, COMMAND_PREVIEW_CHARS)}`).join("; ")}); wait for it`;

  return undefined;
}

/** `realPath` with a missing or dangling path as undefined. */
const resolved = (p: string): string | undefined => {
  const r = realPath(p);

  return r === UNRESOLVABLE ? undefined : r;
};

const lstatOrUndefined = (p: string) => {
  try {
    return lstatSync(p);
  } catch {
    return undefined;
  }
};

/**
 * The git dir of the linked worktree at `worktree`, from its `.git` file and verified both ways: it is a direct child of
 * `<bare>/worktrees` and its `gitdir` file points back at the worktree. Never runs git, so no config or hook of the repo executes.
 */
export function worktreeGitdir(bare: string, worktree: string): string {
  const dotgit = join(worktree, ".git");

  if (!lstatOrUndefined(dotgit)?.isFile()) fail(`${worktree} is not a linked worktree`);
  const m = /^gitdir:\s*(.+)\s*$/m.exec(readFileSync(dotgit, "utf8"));
  const gitdir = m && resolved(resolve(worktree, m[1]!.trim()));
  const realBare = resolved(bare);

  if (!gitdir || !realBare || dirname(gitdir) !== join(realBare, "worktrees")) fail(`${worktree}/.git does not point into ${bare}/worktrees; refusing`);

  const back = existsSync(join(gitdir, "gitdir")) ? readFileSync(join(gitdir, "gitdir"), "utf8").trim() : "";

  if (!back || resolved(resolve(gitdir, back)) !== resolved(dotgit)) fail(`${gitdir} does not belong to ${worktree}; refusing`);

  return gitdir;
}

export interface UnlockDeps {
  now: () => number;
  procs: () => ProcInfo[] | undefined;
  unlink: (path: string) => void;
  record: typeof audit;
}

export const defaultUnlockDeps = (): UnlockDeps => ({ now: Date.now, procs: () => listProcInfo([...GIT_ENV_NAMES], true), unlink: unlinkSync, record: audit });

/** The repo `unlock` acts on: the named one, else the workspace's only one. It must be claimed by `ws`. */
export function repoToUnlock(ws: string, named: string | undefined): string {
  const repos = Object.keys(getWorkspace(readState(), ws).repos);

  if (named) return repos.includes(named) ? named : fail(`${named} is not a repo of ${ws}`);

  return repos.length === 1 ? repos[0]! : fail(`name the repo: overbridge repo unlock <repo> (${repos.join(", ") || "this workspace has none"})`);
}

/** Remove the stale lock of `ws`'s `repo` worktree. Fails with the reason when it may not; returns what it did. */
export function repoUnlock(ws: string, repo: string, deps: UnlockDeps = defaultUnlockDeps()): string {
  const refuse: Refuse = refuser(deps.record, ws, AuditAction.RepoUnlock, () => `${repo}/${LOCK_NAME}`);

  if (!Object.keys(getWorkspace(readState(), ws).repos).includes(repo)) refuse(`${repo} is not a repo of ${ws}`);

  const tree = resolved(worktreePath(ws, repo));
  const home = resolved(wsDir(ws));

  if (!tree || !home || !isInside(tree, home)) return refuse(`${worktreePath(ws, repo)} is not a worktree of ${ws}`);

  let gitdir = "";

  try {
    gitdir = worktreeGitdir(barePath(repo), tree);
  } catch (e) {
    refuse(e instanceof Error ? e.message : String(e));
  }

  const lock = join(gitdir, LOCK_NAME);
  const st = lstatOrUndefined(lock);
  const facts: LockFacts = { gitdir, worktree: tree, now: deps.now(), procs: readProcs(deps) };

  if (st) facts.lock = { regularFile: st.isFile(), mtimeMs: st.mtimeMs };
  const why = unlockRefusal(facts);

  if (why) refuse(why);

  // the lock must still be the file that was judged, and nothing may have started since
  const again = lstatOrUndefined(lock);

  if (!st || !again?.isFile() || again.ino !== st.ino || again.mtimeMs !== st.mtimeMs) refuse(`${lock} changed while it was checked; nothing was removed`);
  const procs = readProcs(deps);

  if (!procs || holdersOf(procs, gitdir, tree).length) refuse("git started in this worktree while the lock was checked; nothing was removed");

  try {
    deps.unlink(lock);
  } catch (e) {
    refuse(`could not remove ${lock}: ${e instanceof Error ? e.message : String(e)}`);
  }

  const age = Math.round((facts.now - st.mtimeMs) / 1000);
  deps.record(ws, AuditAction.RepoUnlock, `${repo}/${LOCK_NAME}`, true, `removed after ${age}s`);

  return `removed ${lock} (${age}s old, no git running in ${tree})`;
}

/** The process list, or undefined when it could not be read (a throw counts as unreadable). */
function readProcs(deps: UnlockDeps): ProcInfo[] | undefined {
  try {
    return deps.procs();
  } catch {
    return undefined;
  }
}
