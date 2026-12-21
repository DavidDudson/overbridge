import type { ReviewerStatus } from "./reviewers";
import type { CiState } from "./pr-look";
import type { StackMark } from "./pr-stacks";

export interface PrRow {
  repo: string;
  number: number;
  title: string;
  url: string;
  author: string;
  draft: boolean;
  updatedAt: string;
  /** GitHub's `mergeable`: `CONFLICTING` is a merge conflict. */
  mergeable?: string;
  /** The PR's head commit. */
  head?: string;
  /** When the head was last pushed (ISO): the watch holds a draft untouched past `watch.draft-hold-hours`. */
  headPushedAt?: string;
  /** GitHub's `mergeStateStatus` (`BEHIND`, `BLOCKED`, `CLEAN`, ...). */
  mergeState?: string;
  /** Unresolved review threads opened by people. */
  humanThreads?: number;
  /** Unresolved review threads opened by bots (Copilot, CodeRabbit, ...): what the watch sends an agent to resolve, whenever they were opened. */
  botThreads?: number;
  /** The PR's head branch, so the watch can recreate a workspace on it. */
  branch?: string;
  /** The branch the PR merges into: another PR's head branch when the two are stacked. */
  base?: string;
  /** The head branch is in a fork, so no PR of the base repo can sit on it. */
  crossRepo?: boolean;
  /** A reviewer is asked and has not answered yet. */
  reviewRequested?: boolean;
  /** In GitHub's merge queue. */
  queued?: boolean;
  /** Auto-merge is on. */
  autoMerge?: boolean;
  /** Merged recently: shown in the list's last section, with `updatedAt` the merge time. */
  merged?: boolean;
  /** Bot login to the ISO time of its newest review or comment on the PR: what the watch's bot trigger reads. */
  activity?: Record<string, string>;
  ci?: CiState;
  /** Names of the failed checks on the head commit, sorted (at most `MAX_FAILING`). */
  failing?: string[];
  /** The head's check list was cut at the query's page, so `failing` may miss some. */
  checksCut?: boolean;
  pending?: string[];
  gated?: boolean;
  /** GitHub's `reviewDecision`. */
  decision?: string;
  /** Copilot and CodeRabbit, from `reviewerStatuses`. */
  bots?: ReviewerStatus[];
  /** Reviews list: whether the review was asked of me directly or of a team of mine. */
  group?: "direct" | "team";
  /** Reviews list: the team (`org/slug`) the request named, for a team row. */
  via?: string;
  /** Reviews list: the review environment opened for this PR, with its held findings. Attached when drawn, never cached. */
  review?: { status: string; kept: number; total: number };
  /** ISO time the row first appeared in its list: when a team review's silence starts. */
  seenAt?: string;
  /** Where the row sits in a stack of PRs, set by `foldStacks` when drawn, never cached. */
  stack?: StackMark;
  /** Reviews list: each reviewer's latest review, with the commit it reviewed, for decorators to read (`prsInput`). */
  reviews?: PrReview[];
}

/** A reviewer's latest review of a PR: who, what they said (`APPROVED`, `COMMENTED`, ...), when, and the commit reviewed. */
export interface PrReview {
  author: string;
  state: string;
  submittedAt?: string;
  commit?: string;
}

/** Age as `5m`, `3h`, `2d`; empty for an unreadable date. */
export function age(iso: string, now = Date.now()): string {
  const ms = now - Date.parse(iso);

  if (!Number.isFinite(ms) || ms < 0) return "";
  const m = Math.floor(ms / 60_000);

  if (m < 60) return `${m}m`;

  if (m < 60 * 24) return `${Math.floor(m / 60)}h`;

  return `${Math.floor(m / 60 / 24)}d`;
}

