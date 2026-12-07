import { existsSync } from "node:fs";
import { join } from "node:path";
import { githubLogin } from "./gh-login";
import { currentWorkspace, repoOf } from "./paths";
import { providerFor } from "./pm/registry";
import { loadRepoConfig } from "./project-config";
import { workspaceZeroComments } from "./scaffold";
import { defaultOf, stackLayers } from "./branch-base";
import { preCommitReplacement } from "./git-hook";
import { withBase } from "./pre-commit";
import { prepareShip, type PreparedShip } from "./ship-prepare";
import { readState } from "./state";
import { syncMain, type SyncResult } from "./sync-main";
import { fail, run } from "./util";
import { watchCovers } from "./watch-scope";

/** The real git, `gh`, config and state behind `overbridge ship prepare` and `overbridge sync-main`. */

const repoDir = (): string => run(["git", "rev-parse", "--show-toplevel"]).stdout || fail("run this from inside a repo worktree");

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
      const replacement = preCommitReplacement(dir, config.preCommit);

      return replacement === undefined ? undefined : withBase(replacement, base);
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
