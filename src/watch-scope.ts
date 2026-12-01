import { getRepo } from "./config";
import { githubLogin } from "./gh-login";
import { metaDir } from "./paths";
import { loadRootLayers, repoOwner } from "./project-config";
import { ownerRepo } from "./repo-slug";
import { localStacks, stackOf } from "./stack";
import { readState } from "./state";
import { run } from "./util";
import { watchKey } from "./watch";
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
  /** The claimed PR is the viewer's own (the @prs list the watch reads holds only your own PRs). */
  own: boolean;
}

/** Mirrors `watch` in `ship prepare`, for a recorded PR: one claimed branch, no stack, a repo the watch covers, and a PR that is yours. */
export const watchTakesFacts = (f: WatchFacts): boolean => f.claims === 1 && f.covered && !f.stacked && f.own;

/** The facts for `ws` and the PR the command names (`target`, or the claimed one); the PR author is read from GitHub only when a PR is claimed. */
function factsOf(ws: string, target?: number): WatchFacts {
  const state = readState();
  const claims = Object.entries(state.workspaces[ws]?.repos ?? {}).filter(([, c]) => c.branch);
  const [repo, claim] = claims[0] ?? [];
  const no = { claims: claims.length, covered: false, stacked: false, own: false };

  // the watch follows the PR the claim records: an unrecorded PR, or another one than the command names, is not handed off
  if (claims.length !== 1 || !repo || !claim || claim.pr === undefined || (target !== undefined && target !== claim.pr)) return no;
  const slug = ownerRepo(getRepo(repo).url);

  if (slug === undefined || state.unwatched?.includes(watchKey(slug, claim.pr))) return no;
  const author = run(["gh", "pr", "view", String(claim.pr), "-R", slug, "--json", "author", "--jq", ".author.login"]);

  return {
    claims: 1,
    covered: watchCovers(repo),
    stacked: (stackOf(localStacks(repo), claim.branch)?.layers.length ?? 0) > 1,
    own: author.ok && author.stdout !== "" && author.stdout === githubLogin(),
  };
}

/** Whether `ws` may wait on CI (`overbridge ci wait` for PR `target`): in a turn the watch started, or when the watch will not take its PR. Unreadable state answers no. */
export function ciWaitAllowed(ws: string, target?: number): boolean {
  try {
    return inWatchTurn(metaDir(), ws) || !watchTakesFacts(factsOf(ws, target));
  } catch {
    return false;
  }
}
