import { existsSync } from "node:fs";
import { join } from "node:path";
import { getRepo } from "./config";
import { githubLogin } from "./gh-login";
import { defaultBranch } from "./git";
import { currentWorkspace, repoOf } from "./paths";
import { providerFor } from "./pm/registry";
import { loadRepoConfig, loadRootLayers, repoOwner } from "./project-config";
import { prepareShip, type PreparedShip } from "./ship-prepare";
import { readState } from "./state";
import { localStacks, stackOf } from "./stack";
import { syncMain, type SyncResult } from "./sync-main";
import { fail, run } from "./util";

/** The real git, `gh`, config and state behind `overbridge ship prepare` and `overbridge sync-main`. */

const repoDir = (): string => run(["git", "rev-parse", "--show-toplevel"]).stdout || fail("run this from inside a repo worktree");

const defaultOf = (repo: string | undefined): string => (repo ? defaultBranch(getRepo(repo)) : "main");

const stackLayers = (repo: string | undefined, branch: string): string[] | undefined => (repo ? stackOf(localStacks(repo), branch)?.layers.map((l) => l.branch) : undefined);

/** Whether the watch is on and its @prs list searches `repo`'s owner (`github-orgs`): it cannot see a PR it does not search. */
function watchCovers(repo: string | undefined): boolean {
  const root = loadRootLayers();
  const owner = repoOwner(repo);
  const orgs = root.githubOrgs.map((o) => o.toLowerCase());

  return root.watch.enabled && (orgs.length === 0 || (owner !== undefined && orgs.includes(owner)));
}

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
    watch: watchCovers(repo),
    singleClaim: Object.values(readState().workspaces[currentWorkspace() ?? ""]?.repos ?? {}).filter((c) => c.branch).length === 1,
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
