import { repoOf } from "./paths";
import { localStacks, stackOf } from "./stack";
import { fetchLower, type StackVerify, verifyStack } from "./stack-verify";
import { fail, run } from "./util";

/** `overbridge stack verify [--fix] [--below a,b]`: the branches under the current one, from its local stack unless named. */
export function stackVerifyBelow(fix: boolean, below: string[] | undefined): StackVerify {
  const dir = run(["git", "rev-parse", "--show-toplevel"]).stdout || fail("run this from inside a repo worktree");
  const git = (args: string[]) => run(["git", ...args], { cwd: dir });
  const branch = git(["branch", "--show-current"]).stdout;
  const repo = repoOf(dir);
  const layers = (repo ? stackOf(localStacks(repo), branch)?.layers.map((l) => l.branch) : undefined) ?? [];
  const lower = below ?? layers.slice(0, Math.max(layers.indexOf(branch), 0));

  // a stale origin ref would make every later check pass against old data
  const fetched = git(["fetch", "origin", "--quiet"]);

  if (!fetched.ok) fail(`could not fetch origin, so the lower branches cannot be checked: ${fetched.stderr || "git fetch failed"}`);

  const unfetched = fetchLower(git, lower);

  if (unfetched) fail(unfetched);

  return verifyStack(git, lower, fix);
}
