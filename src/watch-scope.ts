import { getRepo } from "./config";
import { githubLogin } from "./gh-login";
import { metaDir } from "./paths";
import { loadRootLayers, repoOwner } from "./project-config";
import { ownerRepo } from "./repo-slug";
import { localStacks, stackOf } from "./stack";
import { readState } from "./state";
import { run } from "./util";
import { inWatchTurn } from "./watch-turn";

/** Whether the watch is on and its @prs list searches `repo`'s owner (`github-orgs`): it cannot see a PR it does not search. */
export function watchCovers(repo: string | undefined): boolean {
  const layers = loadRootLayers();
  const owner = repoOwner(repo);
  const orgs = layers.githubOrgs.map((o) => o.toLowerCase());

  return layers.watch.enabled && (orgs.length === 0 || (owner !== undefined && orgs.includes(owner)));
}

/** What decides whether the watch takes a workspace's PR. */
export interface WatchFacts {
  /** Claimed branches in the workspace. */
  claims: number;
  covered: boolean;
  stacked: boolean;
  /** The PR is the viewer's own, or not opened yet (the @prs list the watch reads holds only your own PRs). */
  own: boolean;
}

/** Mirrors `watch` in `ship prepare`: one claimed branch, no stack, a repo the watch covers, and a PR that is yours or not opened. */
export const watchTakesFacts = (f: WatchFacts): boolean => f.claims === 1 && f.covered && !f.stacked && f.own;

/** The facts for `ws`; the PR author is read from GitHub only when a PR is claimed. */
function factsOf(ws: string): WatchFacts {
  const claims = Object.entries(readState().workspaces[ws]?.repos ?? {}).filter(([, c]) => c.branch);
  const [repo, claim] = claims[0] ?? [];

  if (claims.length !== 1 || !repo || !claim) return { claims: claims.length, covered: false, stacked: false, own: false };
  const slug = ownerRepo(getRepo(repo).url);

  const own =
    claim.pr === undefined ||
    (slug !== undefined && run(["gh", "pr", "view", String(claim.pr), "-R", slug, "--json", "author", "--jq", ".author.login"]).stdout === githubLogin());

  return { claims: 1, covered: watchCovers(repo), stacked: stackOf(localStacks(repo), claim.branch) !== undefined, own };
}

/** Whether `ws` may wait on CI (`overbridge ci wait`): in a turn the watch started, or when the watch will not take its PR. Unreadable state answers no. */
export function ciWaitAllowed(ws: string): boolean {
  try {
    return inWatchTurn(metaDir(), ws) || !watchTakesFacts(factsOf(ws));
  } catch {
    return false;
  }
}
