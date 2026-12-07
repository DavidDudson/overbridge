import { getRepo } from "./config";
import { defaultBranch } from "./git";
import { localStacks, stackOf } from "./stack";
import { run } from "./util";

/** The ref a branch is compared with: the layer below it in its stack, else `origin/<default>`. */
export const baseOf = (stackBase: string | null, defaultBranchName: string): string => stackBase ?? `origin/${defaultBranchName}`;

/** The layer below `branch` in `layers` (bottom first), or null on the bottom layer, a one-layer stack or no stack. */
export function stackBaseOf(branch: string, layers: readonly string[] | undefined): string | null {
  const at = layers && layers.length > 1 ? layers.indexOf(branch) : -1;

  return layers && at > 0 ? (layers[at - 1] ?? null) : null;
}

/** The default branch of a registered repo, else `main`. */
export const defaultOf = (repo: string | undefined): string => (repo ? defaultBranch(getRepo(repo)) : "main");

/** The layers of `branch`'s local gh stack, bottom first; undefined when it is not stacked. */
export const stackLayers = (repo: string | undefined, branch: string): string[] | undefined => (repo ? stackOf(localStacks(repo), branch)?.layers.map((l) => l.branch) : undefined);

/** The ref the branch checked out at `dir` is compared with: its stack base, else `origin/<default>`. */
export function branchBase(dir: string, repo: string | undefined): string {
  const branch = run(["git", "branch", "--show-current"], { cwd: dir }).stdout;

  return baseOf(branch ? stackBaseOf(branch, stackLayers(repo, branch)) : null, defaultOf(repo));
}
