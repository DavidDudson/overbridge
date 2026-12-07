import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { recordPr } from "./commands";
import { repoOf } from "./paths";
import { localStacks, stackOf } from "./stack";
import { stackSync, type StackSyncResult } from "./stack-sync";
import { stackVerifyBelow } from "./stack-verify-run";
import { fail, run, spawnCwd } from "./util";

/** Mid-rebase HEAD is detached: the branch being rebased is in `head-name`. */
function rebasedBranch(gitDir: string): string | undefined {
  for (const dir of ["rebase-merge", "rebase-apply"]) {
    try {
      return readFileSync(join(gitDir, dir, "head-name"), "utf8").trim().replace(/^refs\/heads\//, "");
    } catch {
      // not this kind of rebase
    }
  }

  return undefined;
}

/** The real git and gh behind `overbridge stack sync`, run in the current worktree. */
export function stackSyncRun(carryOn: boolean): StackSyncResult {
  const dir = run(["git", "rev-parse", "--show-toplevel"]).stdout || fail("run this from inside a repo worktree");
  const repo = repoOf(dir) ?? fail("this worktree is not in a registered repo");
  const git = (args: string[]) => run(["git", ...args], { cwd: dir });
  const gitDir = git(["rev-parse", "--absolute-git-dir"]).stdout;
  const head = git(["branch", "--show-current"]).stdout;

  return stackSync(carryOn, {
    layers: () => {
      return stackOf(localStacks(repo), head || rebasedBranch(gitDir))?.layers ?? [];
    },
    verify: (branches) => {
      try {
        const v = stackVerifyBelow(true, branches);

        return { ok: v.ok, why: v.layers.flatMap((l) => (l.stop === undefined ? [] : [l.branch + ": " + l.stop])).join("; ") };
      } catch (e) {
        return { ok: false, why: e instanceof Error ? e.message : String(e) };
      }
    },
    gh: (args) => {
      const p = Bun.spawnSync({ cmd: ["gh", "stack", ...args], cwd: spawnCwd(dir), env: { ...process.env, GIT_EDITOR: "true" }, stdout: "pipe", stderr: "pipe" });

      return { ok: p.exitCode === 0, code: p.exitCode ?? 1, stdout: p.stdout.toString().trim(), stderr: p.stderr.toString().trim() };
    },
    git,
    rebasing: () => ["rebase-merge", "rebase-apply"].some((f) => existsSync(join(gitDir, f))),
    record: () => recordPr(repo),
  });
}
