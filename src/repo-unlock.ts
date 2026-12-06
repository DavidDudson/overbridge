import { existsSync, lstatSync, readFileSync, realpathSync, unlinkSync } from "node:fs";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { audit, AuditAction } from "./audit";
import { barePath, isInside, worktreePath, wsDir } from "./paths";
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

/**
 * The processes that may hold the lock: a git process working in the worktree or git dir (its cwd, its command line, its GIT_* variables),
 * or a git process whose cwd could not be read (fail closed), or any process whose GIT_* variables point at them.
 */
export function holdersOf(procs: readonly ProcInfo[], gitdir: string, worktree: string): ProcInfo[] {
  const inScope = (p: string) => isInside(resolve(p), gitdir) || isInside(resolve(p), worktree);

  return procs.filter((p) => {
    const env = GIT_ENV_NAMES.flatMap((n) => (p.env[n] ? [p.env[n]!] : []));

    if (env.some((v) => isAbsolute(v) && inScope(v))) return true;

    if (!isGit(p)) return false;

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

  if (holders.length) return `git is running in this worktree (${holders.map((p) => `pid ${p.pid} ${p.command.slice(0, 60)}`).join("; ")}); wait for it`;

  return undefined;
}

const real = (p: string): string | undefined => {
  try {
    return realpathSync(p);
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
  const st = lstatOrUndefined(dotgit);

  if (!st?.isFile()) fail(`${worktree} is not a linked worktree`);
  const m = /^gitdir:\s*(.+)\s*$/m.exec(readFileSync(dotgit, "utf8"));
  const gitdir = m && real(resolve(worktree, m[1]!.trim()));
  const realBare = real(bare);

  if (!gitdir || !realBare || dirname(gitdir) !== join(realBare, "worktrees")) fail(`${worktree}/.git does not point into ${bare}/worktrees; refusing`);

  const back = existsSync(join(gitdir, "gitdir")) ? readFileSync(join(gitdir, "gitdir"), "utf8").trim() : "";

  if (real(resolve(gitdir, back)) !== real(dotgit)) fail(`${gitdir} does not belong to ${worktree}; refusing`);

  return gitdir;
}

const lstatOrUndefined = (p: string) => {
  try {
    return lstatSync(p);
  } catch {
    return undefined;
  }
};

export interface UnlockDeps {
  now: () => number;
  procs: () => ProcInfo[] | undefined;
  unlink: (path: string) => void;
  record: typeof audit;
}

export const defaultUnlockDeps = (): UnlockDeps => ({ now: Date.now, procs: () => listProcInfo([...GIT_ENV_NAMES], true), unlink: unlinkSync, record: audit });

/** The repo `unlock` acts on: the named one, else the workspace's only one. It must be claimed by `ws`. */
export function unlockRepo(ws: string, named: string | undefined): string {
  const repos = Object.keys(getWorkspace(readState(), ws).repos);

  if (named) return repos.includes(named) ? named : fail(`${named} is not a repo of ${ws}`);

  return repos.length === 1 ? repos[0]! : fail(`name the repo: overbridge repo unlock <repo> (${repos.join(", ") || "this workspace has none"})`);
}

/** Remove the stale lock of `ws`'s `repo` worktree. Fails with the reason when it may not; returns what it did. */
export function repoUnlock(ws: string, repo: string, deps: UnlockDeps = defaultUnlockDeps()): string {
  const target = `${repo}/${LOCK_NAME}`;

  const refuse = (why: string): never => {
    deps.record(ws, AuditAction.RepoUnlock, target, false, why);

    return fail(why);
  };

  if (!Object.keys(getWorkspace(readState(), ws).repos).includes(repo)) refuse(`${repo} is not a repo of ${ws}`);

  const tree = real(worktreePath(ws, repo));

  if (!tree || !real(wsDir(ws)) || !isInside(tree, real(wsDir(ws))!)) refuse(`${worktreePath(ws, repo)} is not a worktree of ${ws}`);

  let gitdir: string;

  try {
    gitdir = worktreeGitdir(barePath(repo), tree!);
  } catch (e) {
    return refuse(e instanceof Error ? e.message : String(e));
  }

  const lock = join(gitdir, LOCK_NAME);
  const st = lstatOrUndefined(lock);
  const facts: LockFacts = { gitdir, worktree: tree!, now: deps.now(), procs: deps.procs() };

  if (st) facts.lock = { regularFile: st.isFile(), mtimeMs: st.mtimeMs };
  const why = unlockRefusal(facts);

  if (why) refuse(why);

  // the lock must still be the file that was judged, and nothing may have started since
  const again = lstatOrUndefined(lock);

  if (!again?.isFile() || again.ino !== st!.ino || again.mtimeMs !== st!.mtimeMs) refuse(`${lock} changed while it was checked; nothing was removed`);

  const holders = deps.procs();

  if (!holders || holdersOf(holders, gitdir, tree!).length) refuse("git started in this worktree while the lock was checked; nothing was removed");

  deps.unlink(lock);
  const age = Math.round((facts.now - st!.mtimeMs) / 1000);
  deps.record(ws, AuditAction.RepoUnlock, target, true, `removed after ${age}s`);

  return `removed ${lock} (${age}s old, no git running in ${tree})`;
}
