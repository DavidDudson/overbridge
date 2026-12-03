import type { ReviewerStatus } from "./reviewers";
import type { CiState } from "./pr-look";
import type { SortMode } from "./sort-mode";
import type { WatchMark } from "./watch";

/** Rows the frame uses besides the PR rows: top border, header, legend, bottom border. */
export const CHROME = 4;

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
  /** GitHub's `mergeStateStatus` (`BEHIND`, `BLOCKED`, `CLEAN`, ...). */
  mergeState?: string;
  /** Unresolved review threads opened by people. */
  humanThreads?: number;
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
  /** GitHub's `reviewDecision`. */
  decision?: string;
  /** Copilot and CodeRabbit, from `reviewerStatuses`. */
  bots?: ReviewerStatus[];
  /** Reviews tab: whether the review was asked of me directly or of a team of mine. */
  group?: "direct" | "team";
  /** Reviews tab: the team (`org/slug`) the request named, for a team row. */
  via?: string;
  /** Reviews tab: the review environment opened for this PR, with its held findings. Attached when drawn, never cached. */
  review?: { status: string; kept: number; total: number };
  /** ISO time the row first appeared in its list: when a team review's silence starts. */
  seenAt?: string;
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

/** What a view needs to draw: the cursor, the scroll and the size of the pane, a footer message and the clock. */
export interface ViewState {
  selected: number;
  offset: number;
  height: number;
  width: number;
  message: string;
  now: number;
  /** How the rows are ordered, for a view to name in its legend. */
  sort?: SortMode;
  /** URLs of the rows silenced now, drawn dim with a bell. */
  silenced?: ReadonlySet<string>;
  /** Watched rows by URL, and when a sidebar last ran the watch tick (ms). */
  watch?: { marks: ReadonlyMap<string, WatchMark>; checkedAt?: number | undefined };
}
