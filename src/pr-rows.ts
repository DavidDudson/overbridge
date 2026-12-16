import type { ReviewerStatus } from "./reviewers";
import type { CiState } from "./pr-look";
import type { SortMode } from "./sort-mode";
import type { WatchMark } from "./watch";
import type { WsCell } from "./pr-workspace";
import type { WatchEntry } from "./state";
import type { StackMark } from "./pr-stacks";
import type { ListDecor } from "./decor-lists";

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
  watch?: { marks: ReadonlyMap<string, WatchMark>; checkedAt?: number | undefined; /** The watch entry of each watched row, by URL. */ entries?: ReadonlyMap<string, WatchEntry> };
  /** The workspace behind each row's PR, by URL. */
  workspaces?: ReadonlyMap<string, WsCell>;
  /** The root config's bindings for the pane, as a legend fragment drawn after the pane's own keys. */
  bound?: string;
  /** What the decorators of the Pull Requests tab say, by PR url: columns before the title, badges after it. */
  decor?: ListDecor | undefined;
}

/** One screen line of a sectioned PR list: a section header, or the row at `row` of the ordered rows. */
export type ScrollLine = { header: unknown } | { row: number };

/** The offset into `lines` (section headers and rows) that keeps row `selected`, and its header when it leads a section, in `body` lines. */
export function scrollLines(lines: readonly ScrollLine[], selected: number, offset: number, body: number): number {
  const at = lines.findIndex((l) => "row" in l && l.row === selected);

  if (at < 0) return 0;
  const first = lines[at - 1] && "header" in lines[at - 1]!;
  const top = first ? at - 1 : at;
  let next = offset;

  if (top < next) next = top;

  if (at >= next + body) next = at - body + 1;

  return Math.max(0, Math.min(next, Math.max(0, lines.length - body)));
}
