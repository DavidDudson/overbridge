import { existsSync, lstatSync, mkdirSync, readdirSync } from "node:fs";
import { basename, join } from "node:path";
import { audit, type Refuse, refuser } from "./audit";
import { loadRepos } from "./config";
import { AuditAction } from "./history";
import { registeredWorktrees } from "./orphan";
import { barePath, isInside, realPath, UNRESOLVABLE, wsTmpPath } from "./paths";
import { getWorkspace, readState } from "./state";
import { run, type RunResult } from "./util";

/**
 * `overbridge scratch-tree <repo> <rev>`: a detached worktree of a repo this workspace claims, for before/after
 * measurements and the like, in the workspace's scratch folder (its `TMPDIR`). It is removed with the workspace,
 * and `overbridge scratch-tree rm <path>` removes one earlier. It touches no branch and no claim.
 */

/** Scratch trees a workspace may hold at once. */
export const MAX_SCRATCH_TREES = 5;

/** Longest rev accepted. */
export const MAX_REV_LENGTH = 200;

const SHORT_SHA_LENGTH = 8;

export const scratchRoot = (ws: string): string => join(wsTmpPath(ws), "scratch");

export type Git = (args: string[]) => RunResult;

/** Hooks of the repo never run for a scratch tree. */
const gitIn = (bare: string): Git => (args) => run(["git", "-C", bare, "-c", "core.hooksPath=/dev/null", ...args]);

export interface ScratchDeps {
  git: (bare: string) => Git;
  record: typeof audit;
}

export const defaultScratchDeps = (): ScratchDeps => ({ git: gitIn, record: audit });

/**
 * The scratch folder with symlinks resolved, only when it is a real folder at its own place: the agent writes inside its TMPDIR, so a
 * `scratch` that is a symlink would turn every containment check into a check against wherever it points. Undefined when it is missing or not so.
 */
export function trustedScratchRoot(ws: string): string | undefined {
  const dir = scratchRoot(ws);

  try {
    if (!lstatSync(dir).isDirectory()) return undefined;
  } catch {
    return undefined;
  }

  const base = realPath(wsTmpPath(ws));

  return base !== UNRESOLVABLE && realPath(dir) === join(base, "scratch") ? realPath(dir) : undefined;
}

/** The scratch trees of `ws` that exist, by path. */
export function scratchTrees(ws: string): string[] {
  const dir = trustedScratchRoot(ws);

  return dir ? readdirSync(dir).sort().map((n) => join(dir, n)) : [];
}

/** A rev as one plain word git cannot read as an option or a range: refs, shas and `origin/x`. */
export const REV_RE = new RegExp(`^[A-Za-z0-9_][A-Za-z0-9._/@^~-]{0,${MAX_REV_LENGTH - 1}}$`);

/** Add a detached worktree of `repo` at `rev` for `ws` and return its path. */
export function createScratchTree(ws: string, repo: string, rev: string, deps: ScratchDeps = defaultScratchDeps()): string {
  const refuse: Refuse = refuser(deps.record, ws, AuditAction.ScratchTree, () => `${repo} ${rev}`);

  if (!Object.keys(getWorkspace(readState(), ws).repos).includes(repo)) refuse(`${repo} is not a repo of ${ws}`);

  if (!REV_RE.test(rev) || rev.includes("..")) refuse(`${rev} is not a plain branch, tag or commit`);
  const bare = barePath(repo);

  if (!existsSync(bare)) refuse(`${repo} has no clone here`);
  const git = deps.git(bare);
  const sha = git(["rev-parse", "--verify", "--quiet", "--end-of-options", `${rev}^{commit}`]);

  if (!sha.ok || !/^[0-9a-f]{40,64}$/.test(sha.stdout)) refuse(`${rev} is not a commit in ${repo}; fetch it first if it is new`);

  const dir = scratchRoot(ws);

  if (existsSync(dir) && !trustedScratchRoot(ws)) refuse(`${dir} is not a plain folder; remove it by hand`);

  if (scratchTrees(ws).length >= MAX_SCRATCH_TREES) refuse(`${MAX_SCRATCH_TREES} scratch trees exist; remove one with overbridge scratch-tree rm <path>`);

  const base = `${repo}-${sha.stdout.slice(0, SHORT_SHA_LENGTH)}`;
  let path = join(dir, base);

  for (let n = 2; existsSync(path); n++) path = join(dir, `${base}-${n}`);

  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const added = git(["worktree", "add", "--quiet", "--detach", path, sha.stdout]);

  if (!added.ok) refuse(`git worktree add failed: ${added.stderr.split("\n")[0]}`);
  deps.record(ws, AuditAction.ScratchTree, `${repo} ${rev} -> ${basename(path)}`, true);

  return path;
}

/** The repo whose clone has `path` registered as a worktree. */
const repoOfTree = (path: string): string | undefined => Object.keys(loadRepos()).find((r) => registeredWorktrees(r).some((w) => realPath(w) === path));

/** Remove one of `ws`'s scratch trees. Only a direct child of its scratch folder can be named. */
export function removeScratchTree(ws: string, path: string, deps: ScratchDeps = defaultScratchDeps()): string {
  const refuse: Refuse = refuser(deps.record, ws, AuditAction.ScratchRemove, () => path);
  const dir = trustedScratchRoot(ws);
  const tree = realPath(path);

  if (!dir || tree === UNRESOLVABLE || !isInside(tree, dir) || tree === dir || realPath(join(tree, "..")) !== dir) refuse(`${path} is not one of this workspace's scratch trees`);
  const repo = repoOfTree(tree);

  if (!repo) refuse(`${path} is not a registered worktree`);
  const r = deps.git(barePath(repo))(["worktree", "remove", "--force", tree]);

  if (!r.ok) refuse(`git worktree remove failed: ${r.stderr.split("\n")[0]}`);
  deps.git(barePath(repo))(["worktree", "prune"]);
  deps.record(ws, AuditAction.ScratchRemove, `${repo} ${basename(tree)}`, true);

  return `removed ${tree}`;
}

/** Remove every scratch tree of `ws` from its clones, before its folder goes. Returns the ones that would not go. A scratch folder that is not a plain one is left alone. */
export function dropScratchTrees(ws: string, git: (bare: string) => Git = gitIn): string[] {
  const dir = trustedScratchRoot(ws);

  if (!dir) return [];
  const failed: string[] = [];

  for (const repo of Object.keys(loadRepos())) {
    const bare = barePath(repo);

    if (!existsSync(bare)) continue;
    let removed = false;

    for (const w of registeredWorktrees(repo)) {
      const tree = realPath(w);

      if (tree === UNRESOLVABLE || !isInside(tree, dir) || tree === dir) continue;

      if (git(bare)(["worktree", "remove", "--force", tree]).ok) removed = true;
      else failed.push(tree);
    }

    if (removed) git(bare)(["worktree", "prune"]);
  }

  return failed;
}
