import { metaDir } from "./paths";
import { loadRootLayers, repoOwner } from "./project-config";
import { readState } from "./state";
import { localStacks, stackOf } from "./stack";
import { inWatchTurn } from "./watch-turn";

/** Whether the watch is on and its @prs list searches `repo`'s owner (`github-orgs`): it cannot see a PR it does not search. */
export function watchCovers(repo: string | undefined): boolean {
  const layers = loadRootLayers();
  const owner = repoOwner(repo);
  const orgs = layers.githubOrgs.map((o) => o.toLowerCase());

  return layers.watch.enabled && (orgs.length === 0 || (owner !== undefined && orgs.includes(owner)));
}

/** Whether the watch takes `ws`'s PR: one claimed branch, not on a stack, in a repo the watch covers. */
export function watchTakes(ws: string): boolean {
  const claims = Object.entries(readState().workspaces[ws]?.repos ?? {}).filter(([, c]) => c.branch);

  if (claims.length !== 1) return false;
  const [repo, claim] = claims[0]!;

  return watchCovers(repo) && stackOf(localStacks(repo), claim.branch) === undefined;
}

/**
 * Whether `ws` may wait on CI (`overbridge ci wait`): during a turn the watch started, or when the watch will
 * not take its PR (a stack, several claimed branches, the watch off). Anything unreadable answers no.
 */
export function ciWaitAllowed(ws: string): boolean {
  try {
    return inWatchTurn(metaDir(), ws) || !watchTakes(ws);
  } catch {
    return false;
  }
}
