import { type CheckRecord, checkFailed, type HistoryRecord } from "./history";

export interface PrRow {
  ws: string;
  /** `owner/name`, or the overbridge repo name when it has no GitHub remote. */
  repo: string;
  number: number;
  url?: string;
  state: string;
  /** The work item the workspace is on, if any. */
  item?: string;
  /** Finished turns the agent spent on it. */
  turns: number;
  /** Cost in USD of those turns; absent when none could be priced. */
  costUsd?: number;
  /** Turns of this PR that had usage but no price. */
  unpricedTurns: number;
  /** `overbridge check` runs of the same command that followed a failed run of it. */
  checkReruns: number;
  commits?: number;
  /** Commits after the PR was opened: the rework after the first push. */
  commitsAfterOpen?: number;
  createdAt?: string;
  readyAt?: string;
  firstGreenAt?: string;
  firstReviewAt?: string;
  approvedAt?: string;
  mergedAt?: string;
  /** Opened to first green CI, first green to merge, opened to merge. */
  openToGreenMs?: number;
  greenToMergeMs?: number;
  openToMergeMs?: number;
  /** Ready for review to the first review, and the first review to approval. */
  reviewWaitMs?: number;
  reviewResolveMs?: number;
}

/** Runs of a check command that came after a failed run of the same command in the same repo, with their time. */
export function checkReruns(records: readonly HistoryRecord[]): { at: number; repo: string }[] {
  const failed = new Map<string, boolean>();
  const out: { at: number; repo: string }[] = [];
  const runs = records.filter((r): r is CheckRecord => r.kind === "check").sort((a, b) => a.at - b.at);

  for (const r of runs) {
    // a stop from the @perf check queue view is neither a rerun nor a pass or failure: what came before still stands
    if (r.killed) continue;
    const key = `${r.repo}|${r.command}`;

    if (failed.get(key)) out.push({ at: r.at, repo: r.repo });
    failed.set(key, checkFailed(r));
  }

  return out;
}

/** A workspace's trip from creation to merge. */
export interface CycleRow {
  ws: string;
  items: string[];
  createdAt?: string;
  /** The earliest first commit of its PRs. */
  firstCommitAt?: string;
  /** The earliest PR opened. */
  prOpenedAt?: string;
  /** When its last PR merged; absent until every PR (but a closed one) has. */
  mergedAt?: string;
  toFirstCommitMs?: number;
  toPrMs?: number;
  toMergeMs?: number;
  totalMs?: number;
}

