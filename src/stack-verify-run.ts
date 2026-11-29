import { repoOf } from "./paths";
import { localStacks, stackOf } from "./stack";
import { type StackVerify, verifyStack } from "./stack-verify";
import { fail, run } from "./util";

/** `overbridge stack verify [--fix] [--below a,b]`: the branches under the current one, from its local stack unless named. */
export function stackVerifyBelow(fix: boolean, below: string[] | undefined): StackVerify {
  const dir = run(["git", "rev-parse", "--show-toplevel"]).stdout || fail("run this from inside a repo worktree");
  const git = (args: string[]) => run(["git", ...args], { cwd: dir });
  const branch = git(["branch", "--show-current"]).stdout;
  const repo = repoOf(dir);
  const layers = (repo ? stackOf(localStacks(repo), branch)?.layers.map((l) => l.branch) : undefined) ?? [];
  const lower = below ?? layers.slice(0, Math.max(layers.indexOf(branch), 0));

  git(["fetch", "origin", "--quiet"]);

  return verifyStack(git, lower, fix);
}
