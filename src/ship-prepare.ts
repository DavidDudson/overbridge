import { isRecord, type RunResult } from "./util";

/**
 * `overbridge ship prepare`: what `ship-pr` steps 1 and 2 gather with a dozen commands, as one JSON blob. Read-only.
 * `own` is ADMIN only: an owner or org admin runs without asking; anything else is someone else's repo.
 */

export interface PreparedShip {
  repo: string | null;
  branch: string | null;
  detached: boolean;
  onDefault: boolean;
  defaultBranch: string;
  /** The workspace holds a claim on this branch. */
  claimed: boolean;
  /** Layers of the branch's local gh stack, bottom first; null when it is not stacked. */
  stack: string[] | null;
  /** The branch below this one in the stack; null on the bottom layer or when not stacked. */
  stackBase: string | null;
  permission: string;
  own: boolean;
  item: { id: string; title: string | null; url: string } | null;
  /** `<base>..HEAD`: the commits already on the branch. */
  ahead: { sha: string; subject: string }[];
  dirty: boolean;
  pr: { number: number; url: string; isDraft: boolean; baseRefName: string } | null;
  /** `review.ship-pr`: whether the panel runs before the push. */
  reviewShipPr: boolean;
}

export interface PrepareDeps {
  git: (args: string[]) => RunResult;
  gh: (args: string[]) => RunResult;
  repo: string | undefined;
  defaultBranch: string;
  claimedBranch: (repo: string) => string | undefined;
  stackOf: (branch: string) => string[] | undefined;
  itemFromBranch: (branch: string) => string | undefined;
  itemTitle: (id: string) => string | undefined;
  itemLink: (id: string) => string;
  reviewShipPr: boolean;
}

const isPr = (v: unknown): v is NonNullable<PreparedShip["pr"]> => isRecord(v) && "number" in v && "url" in v && "isDraft" in v && "baseRefName" in v;

function readPr(r: RunResult): PreparedShip["pr"] {
  if (!r.ok || !r.stdout) return null;

  try {
    const v: unknown = JSON.parse(r.stdout);

    return isPr(v) ? v : null;
  } catch {
    return null;
  }
}

export function prepareShip(deps: PrepareDeps): PreparedShip {
  const git = (...args: string[]) => deps.git(args).stdout;
  const name = git("branch", "--show-current");
  const branch = name === "" ? null : name;
  const layers = branch ? (deps.stackOf(branch) ?? null) : null;
  const at = branch && layers ? layers.indexOf(branch) : -1;
  const stack = layers && layers.length > 1 ? layers : null;
  const stackBase = stack && at > 0 ? (stack[at - 1] ?? null) : null;
  const base = stackBase ?? `origin/${deps.defaultBranch}`;
  const permission = deps.gh(["repo", "view", "--json", "viewerPermission", "--jq", ".viewerPermission"]).stdout;
  const id = branch ? deps.itemFromBranch(branch) : undefined;

  const ahead = git("log", "--format=%h%x09%s", `${base}..HEAD`)
    .split("\n")
    .filter(Boolean)
    .map((l) => {
      const [sha = "", ...subject] = l.split("\t");

      return { sha, subject: subject.join("\t") };
    });

  return {
    repo: deps.repo ?? null,
    branch,
    detached: branch === null,
    onDefault: branch === deps.defaultBranch,
    defaultBranch: deps.defaultBranch,
    claimed: deps.repo !== undefined && branch !== null && deps.claimedBranch(deps.repo) === branch,
    stack,
    stackBase,
    permission,
    own: permission === "ADMIN",
    item: id === undefined ? null : { id, title: deps.itemTitle(id) ?? null, url: deps.itemLink(id) },
    ahead,
    dirty: git("status", "--porcelain") !== "",
    pr: readPr(deps.gh(["pr", "view", "--json", "number,url,isDraft,baseRefName"])),
    reviewShipPr: deps.reviewShipPr,
  };
}
