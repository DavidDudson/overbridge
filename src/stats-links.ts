

/**
 * What each workspace worked on: the repos and branches it claimed, their PRs (number, url, stack layer, state, merged
 * time) and the work items. The export joins tokens and time to these. Claims go when a workspace is removed, so the
 * links are kept in `<meta>/links/<ws>.json`, refreshed by every export and when the workspace is removed, and merged
 * with what an earlier snapshot saw (a re-bound workspace keeps the PRs it left).
 */

type PrState = "open" | "draft" | "merged" | "closed" | "unknown";

interface PrLink {
  number: number;
  url?: string;
  state?: PrState;
  /** ISO time the PR merged. */
  mergedAt?: string;
  createdAt?: string;
  /** Position in a gh-stack stack, 1-based from the bottom. */
  layer?: { n: number; of: number };
  /** The stack's PR numbers, bottom first; absent when unstacked. */
  stack?: number[];
  /**
   * The PR's lifecycle, read from GitHub once when it is exported or its workspace is removed (never polled). All ISO times.
   * `readyAt`: when it left draft (or was opened ready); `firstGreenAt`: when its CI first went green;
   * `firstReviewAt`: the first review by someone other than its author; `approvedAt`: the first approval;
   * `firstCommitAt`: its first commit.
   */
  readyAt?: string;
  firstGreenAt?: string;
  firstReviewAt?: string;
  approvedAt?: string;
  firstCommitAt?: string;
  /** Commits on the branch, and those committed after the PR was opened (the first push, to within the time between pushing and opening). */
  commits?: number;
  commitsAfterOpen?: number;
  /** Epoch ms the lifecycle was read; a merged PR with this is never read again. */
  lifecycleAt?: number;
}

interface RepoLink {
  /** The repo's name in overbridge. */
  repo: string;
  /** `owner/name` of its GitHub remote, when it has one. */
  slug?: string;
  branch?: string;
  /** The PR the workspace's claim names. */
  claimedPr?: number;
  prs: PrLink[];
  /** What the claim was moved from by a re-bind. */
  reboundFrom?: { branch: string; pr?: number };
}

interface ItemLink {
  id: string;
  provider: "github" | "jira" | "unknown";
  title?: string;
  url?: string;
}

export interface WorkspaceLinks {
  /** Version of this record's shape. */
  v: 1;
  ws: string;
  /** Epoch ms the links were read. */
  observedAt: number;
  /** ISO time the workspace was created. */
  created?: string;
  agent: string;
  repos: RepoLink[];
  items: ItemLink[];
}

