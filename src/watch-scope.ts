import { loadRootLayers, repoOwner } from "./project-config";

/** Whether the watch is on and its @prs list searches `repo`'s owner (`github-orgs`): it cannot see a PR it does not search. */
export function watchCovers(repo: string | undefined): boolean {
  const layers = loadRootLayers();
  const owner = repoOwner(repo);
  const orgs = layers.githubOrgs.map((o) => o.toLowerCase());

  return layers.watch.enabled && (orgs.length === 0 || (owner !== undefined && orgs.includes(owner)));
}
