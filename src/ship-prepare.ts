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
  pr: { number: number; url: string; isDraft: boolean; baseRefName: string; author?: { login: string } } | null;
  /** `review.ship-pr`: whether the panel runs before the push. */
  reviewShipPr: boolean;
  /** Zero-comments mode is on for this workspace: add no comments and make no README or docs edits (the workspace's own setting, else the repo's `agent.zero-comments`). */
  zeroComments: boolean;
  /** overbridge will watch the open PR, so the skill run ends once it is open: root `watch.enabled` for this repo's owner and a PR that is yours or not opened yet; every layer of a stack and every claimed branch counts. */
  watch: boolean;
  /** What runs the repo's pre-commit tools over the branch's changes before the push (`overbridge check <repo> --pre-commit`), base filled in; absent when agent commits run the hook as usual. */
  preCommit?: string;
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
  zeroComments: boolean;
  /** Root `watch.enabled`. */
  watch: boolean;
  /** The pre-commit hook's replacement with `{base}` filled in as `base`; undefined when commits run the hook. */
  preCommit: (base: string) => string | undefined;
  /** The `gh` user's login; read only when a PR exists. */
  viewer: () => string | undefined;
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

/** The ref a branch is compared with: the layer below it in its stack, else `origin/<default>`. */
export const baseOf = (stackBase: string | null, defaultBranch: string): string => stackBase ?? `origin/${defaultBranch}`;

/** The layer below `branch` in `layers` (bottom first), or null on the bottom layer, a one-layer stack or no stack. */
export function stackBaseOf(branch: string, layers: readonly string[] | undefined): string | null {
  const at = layers && layers.length > 1 ? layers.indexOf(branch) : -1;

  return layers && at > 0 ? (layers[at - 1] ?? null) : null;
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
  const stack = layers && layers.length > 1 ? layers : null;
  const stackBase = branch ? stackBaseOf(branch, stack ?? undefined) : null;
  const base = baseOf(stackBase, deps.defaultBranch);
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

  const preCommit = deps.preCommit(base);
  const pr = readPr(deps.gh(["pr", "view", "--json", "number,url,isDraft,baseRefName,author"]), errors);

  const prepared: PreparedShip = {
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
    pr,
    reviewShipPr: deps.reviewShipPr,
    zeroComments: deps.zeroComments,
    // the @prs list the watch reads holds only your own PRs
    watch: deps.watch && (pr === null || pr.author?.login === deps.viewer()),
    errors,
  };

  return preCommit === undefined ? prepared : { ...prepared, preCommit };
}
