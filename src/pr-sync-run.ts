import { existsSync } from "node:fs";
import { join } from "node:path";
import { getRepo } from "./config";
import { defaultBranch } from "./git";
import type { PrChecksTarget } from "./pr-checks";
import { statusFor } from "./pr-status-cmd";
import { prSync, Progress, type PrSyncResult } from "./pr-sync";
import { repoOf } from "./paths";
import { localStacks, stackOf } from "./stack";
import { syncMain } from "./sync-main";
import { run } from "./util";

/** The real git behind `overbridge pr sync`, run in the PR's worktree. */
export async function prSyncRun(target: PrChecksTarget, o: { rebase: boolean; continue: boolean; noPush: boolean }): Promise<PrSyncResult> {
  const dir = target.dir;
  const repo = repoOf(dir);
  const name = dir.split("/").filter(Boolean).pop() ?? "";
  const git = (args: string[]) => run(["git", ...args], { cwd: dir });
  const gitDir = git(["rev-parse", "--absolute-git-dir"]).stdout;
  const exists = (f: string) => existsSync(join(gitDir, f));

  return prSync(
    { ...o, repo: name },
    {
      git,
      sync: (rebase) =>
        syncMain(repo ? defaultBranch(getRepo(repo)) : "main", rebase, {
          git,
          stackLayers: (branch) => (repo ? stackOf(localStacks(repo), branch)?.layers.length : undefined) ?? 0,
          inProgress: () => ["MERGE_HEAD", "rebase-merge", "rebase-apply"].some(exists),
        }),
      inProgress: () => (exists("MERGE_HEAD") ? Progress.Merge : exists("rebase-merge") || exists("rebase-apply") ? Progress.Rebase : undefined),
      // the push moved the PR's head: read GitHub again
      status: async () => {
        const head = git(["rev-parse", "HEAD"]).stdout;

        return statusFor({ ...target, head }, true);
      },
    },
  );
}
