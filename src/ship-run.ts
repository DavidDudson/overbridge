import { existsSync } from "node:fs";
import { join } from "node:path";
import { getRepo } from "./config";
import { githubLogin } from "./gh-login";
import { defaultBranch } from "./git";
import { currentWorkspace, repoOf } from "./paths";
import { providerFor } from "./pm/registry";
import { loadRepoConfig } from "./project-config";
import { workspaceZeroComments } from "./scaffold";
import { preCommitRun } from "./git-hook";
import { withBase } from "./pre-commit";
import { baseOf, prepareShip, type PreparedShip, stackBaseOf } from "./ship-prepare";
import { readState } from "./state";
import { localStacks, stackOf } from "./stack";
import { syncMain, type SyncResult } from "./sync-main";
import { fail, run } from "./util";
import { watchCovers } from "./watch-scope";

/** The real git, `gh`, config and state behind `overbridge ship prepare` and `overbridge sync-main`. */

const repoDir = (): string => run(["git", "rev-parse", "--show-toplevel"]).stdout || fail("run this from inside a repo worktree");

const defaultOf = (repo: string | undefined): string => (repo ? defaultBranch(getRepo(repo)) : "main");

const stackLayers = (repo: string | undefined, branch: string): string[] | undefined => (repo ? stackOf(localStacks(repo), branch)?.layers.map((l) => l.branch) : undefined);

export function shipPrepare(): PreparedShip {
  const dir = repoDir();
  const repo = repoOf(dir);
  const config = loadRepoConfig(dir);
  const pm = config.projectManagement;
  const provider = pm ? providerFor(pm, dir) : undefined;

  return prepareShip({
    git: (args) => run(["git", ...args], { cwd: dir }),
    gh: (args) => run(["gh", ...args], { cwd: dir }),
    repo,
    defaultBranch: defaultOf(repo),
    claimedBranch: (r) => readState().workspaces[currentWorkspace() ?? ""]?.repos[r]?.branch,
    stackOf: (branch) => stackLayers(repo, branch),
    itemFromBranch: (branch) => provider?.idFromBranch(branch),
    itemTitle: (id) => provider?.title(id),
    itemLink: (id) => provider?.link(id) ?? "",
    reviewShipPr: config.review.shipPr,
    zeroComments: workspaceZeroComments(currentWorkspace() ?? ""),
    preCommit: (base) => {
      const run = preCommitRun(dir, config.preCommit);

      return run === undefined ? undefined : withBase(run, base);
    },
    watch: watchCovers(repo),
    viewer: () => {
      try {
        return githubLogin();
      } catch {
        return undefined;
      }
    },
  });
}

/** The ref the branch checked out at `dir` is compared with: its stack base, else `origin/<default>`. */
export function branchBase(dir: string, repo: string | undefined): string {
  const branch = run(["git", "branch", "--show-current"], { cwd: dir }).stdout;

  return baseOf(branch ? stackBaseOf(branch, stackLayers(repo, branch)) : null, defaultOf(repo));
}

export function syncMainRun(rebase: boolean): SyncResult {
  const dir = repoDir();
  const repo = repoOf(dir);
  const gitDir = run(["git", "rev-parse", "--absolute-git-dir"], { cwd: dir }).stdout;

  return syncMain(defaultOf(repo), rebase, {
    git: (args) => run(["git", ...args], { cwd: dir }),
    stackLayers: (branch) => stackLayers(repo, branch)?.length ?? 0,
    inProgress: () => ["MERGE_HEAD", "rebase-merge", "rebase-apply"].some((f) => existsSync(join(gitDir, f))),
  });
}
