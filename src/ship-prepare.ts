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
  /** Root `watch.enabled`: overbridge watches the open PR, so a single PR's skill run ends once it is open. */
  watch: boolean;
  /** Reads that failed (git, gh), so a blank field is not mistaken for a real answer. Empty when every read worked. */
  errors: string[];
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
  watch: boolean;
}

const isPr = (v: unknown): v is NonNullable<PreparedShip["pr"]> => isRecord(v) && "number" in v && "url" in v && "isDraft" in v && "baseRefName" in v;

/** `gh pr view` says this, with a failing exit, when the branch has no PR yet: that is an answer, not a failure. */
const NO_PR = /no pull requests? found/i;

function readPr(r: RunResult, errors: string[]): PreparedShip["pr"] {
  if (!r.ok) {
    if (!NO_PR.test(r.stderr)) errors.push(`gh pr view failed, so the PR is unknown: ${r.stderr || `exit ${r.code}`}`);

    return null;
  }

  if (!r.stdout) return null;

  try {
    const v: unknown = JSON.parse(r.stdout);

    if (isPr(v)) return v;
    errors.push("gh pr view printed something that is not a PR");

    return null;
  } catch {
    errors.push("gh pr view printed something that is not JSON");

    return null;
  }
}

export function prepareShip(deps: PrepareDeps): PreparedShip {
  const errors: string[] = [];

  const git = (...args: string[]) => {
    const r = deps.git(args);

    if (!r.ok) errors.push(`git ${args[0]} failed: ${r.stderr || `exit ${r.code}`}`);

    return r.stdout;
  };

  const name = git("branch", "--show-current");
  const branch = name === "" ? null : name;
  const layers = branch ? (deps.stackOf(branch) ?? null) : null;
  const at = branch && layers ? layers.indexOf(branch) : -1;
  const stack = layers && layers.length > 1 ? layers : null;
  const stackBase = stack && at > 0 ? (stack[at - 1] ?? null) : null;
  const base = stackBase ?? `origin/${deps.defaultBranch}`;
  const viewed = deps.gh(["repo", "view", "--json", "viewerPermission", "--jq", ".viewerPermission"]);
  const permission = viewed.stdout;

  if (!viewed.ok) errors.push(`gh repo view failed, so ownership is unknown: ${viewed.stderr || `exit ${viewed.code}`}`);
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
    pr: readPr(deps.gh(["pr", "view", "--json", "number,url,isDraft,baseRefName"]), errors),
    reviewShipPr: deps.reviewShipPr,
    watch: deps.watch,
    errors,
  };
}
