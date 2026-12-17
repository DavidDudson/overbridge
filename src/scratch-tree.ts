import { existsSync, lstatSync } from "node:fs";
import { join } from "node:path";
import { loadRepos } from "./config";
import { registeredWorktrees } from "./orphan";
import { barePath, isInside, realPath, UNRESOLVABLE, wsTmpPath } from "./paths";
import { run, type RunResult } from "./util";

/**
 * The scratch trees of `overbridge scratch-tree` (served by `ob`, crates/ob-work) are registered in the shared bare clone, so removing a
 * workspace's folder must unregister them first: `dropScratchTrees` stays here until `rm` itself is ported.
 */

export const scratchRoot = (ws: string): string => join(wsTmpPath(ws), "scratch");

export type Git = (args: string[]) => RunResult;

/** Hooks of the repo never run for a scratch tree. */
const gitIn = (bare: string): Git => (args) => run(["git", "-C", bare, "-c", "core.hooksPath=/dev/null", ...args]);

/**
 * The scratch folder with symlinks resolved, only when it is a real folder at its own place: the agent writes inside its TMPDIR, so a
 * `scratch` that is a symlink would turn every containment check into a check against wherever it points. Undefined when it is missing or not so.
 */
function trustedScratchRoot(ws: string): string | undefined {
  const dir = scratchRoot(ws);

  try {
    if (!lstatSync(dir).isDirectory()) return undefined;
  } catch {
    return undefined;
  }

  const base = realPath(wsTmpPath(ws));

  return base !== UNRESOLVABLE && realPath(dir) === join(base, "scratch") ? realPath(dir) : undefined;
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
