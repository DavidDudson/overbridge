import { type CheckRecord, checkFailed, foldHistory, type HistoryRecord } from "./history";
import type { PriceTable } from "./prices";
import type { PrLink, RepoLink, WorkspaceLinks } from "./stats-links";

/**
 * What each PR cost and how long it took, from the workspace's history joined to its links snapshot: turns, cost, check
 * reruns after a failure, commits after the first push, and the lifecycle times (open, ready, first green CI, first review,
 * approval, merge). Everything GitHub knows was read once into the snapshot (`readLinks`), so nothing here calls `gh`.
 *
 * A workspace's turns and check runs belong to one of its PRs by time: to the last PR opened before them, or to the first
 * when they came earlier. A workspace with one PR (the usual case) gives it all.
 */

const ms = (iso: string | undefined): number | undefined => {
  const t = iso === undefined ? Number.NaN : Date.parse(iso);

  return Number.isNaN(t) ? undefined : t;
};

/** `to - from` in ms, or undefined when either is unknown or `to` is before `from`. */
export function between(from: string | undefined, to: string | undefined): number | undefined {
  const a = ms(from);
  const b = ms(to);

  return a === undefined || b === undefined || b < a ? undefined : b - a;
}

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
    // a stop from the @checks tab is neither a rerun nor a pass or failure: what came before still stands
    if (r.killed) continue;
    const key = `${r.repo}|${r.group ?? r.command}`;

    if (failed.get(key)) out.push({ at: r.at, repo: r.repo });
    failed.set(key, checkFailed(r));
  }

  return out;
}

interface Candidate {
  repo: RepoLink;
  pr: PrLink;
}

/** The PR a thing at `at` belongs to: the last opened by then, else the first; with unknown open times, the claimed PR. */
export function owner(cands: readonly Candidate[], at: number): Candidate | undefined {
  if (cands.length <= 1) return cands[0];
  const dated = cands.map((c) => ({ c, t: ms(c.pr.createdAt) }));

  if (dated.some((d) => d.t === undefined)) return cands.find((c) => c.repo.claimedPr === c.pr.number) ?? cands[cands.length - 1];
  const sorted = dated.sort((a, b) => a.t! - b.t!);

  return (sorted.filter((d) => d.t! <= at).pop() ?? sorted[0])!.c;
}

/** One workspace's PR rows. `prices` is the root config's price table. */
export function prRows(ws: string, records: readonly HistoryRecord[], links: WorkspaceLinks | undefined, prices?: PriceTable): PrRow[] {
  if (!links) return [];
  const cands: Candidate[] = links.repos.flatMap((repo) => repo.prs.map((pr) => ({ repo, pr })));

  if (!cands.length) return [];
  const rows = new Map<Candidate, PrRow>();

  for (const c of cands) {
    const p = c.pr;
    const row: PrRow = { ws, repo: c.repo.slug ?? c.repo.repo, number: p.number, state: p.state ?? "unknown", turns: 0, unpricedTurns: 0, checkReruns: 0 };
    const item = links.items[0]?.id;

    if (item) row.item = item;

    for (const k of ["url", "commits", "commitsAfterOpen", "createdAt", "readyAt", "firstGreenAt", "firstReviewAt", "approvedAt", "mergedAt"] as const) {
      if (p[k] !== undefined) Object.assign(row, { [k]: p[k] });
    }

    const open = between(p.createdAt, p.firstGreenAt);
    const toMerge = between(p.firstGreenAt, p.mergedAt);
    const total = between(p.createdAt, p.mergedAt);
    const wait = between(p.readyAt, p.firstReviewAt);
    const resolve = between(p.firstReviewAt, p.approvedAt);

    if (open !== undefined) row.openToGreenMs = open;

    if (toMerge !== undefined) row.greenToMergeMs = toMerge;

    if (total !== undefined) row.openToMergeMs = total;

    if (wait !== undefined) row.reviewWaitMs = wait;

    if (resolve !== undefined) row.reviewResolveMs = resolve;
    rows.set(c, row);
  }

  for (const t of foldHistory(records, undefined, prices).turns) {
    const row = rows.get(owner(cands, t.start)!);

    if (!row) continue;
    row.turns++;

    if (t.costUsd !== undefined) row.costUsd = (row.costUsd ?? 0) + t.costUsd;
    else if (t.usage) row.unpricedTurns++;
  }

  for (const r of checkReruns(records)) {
    const own = owner(cands.filter((c) => (c.repo.slug ?? c.repo.repo) === r.repo || c.repo.repo === r.repo), r.at);

    if (own) rows.get(own)!.checkReruns++;
  }

  return [...rows.values()];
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

const earliest = (times: (string | undefined)[]) => times.filter((t): t is string => ms(t) !== undefined).sort((a, b) => ms(a)! - ms(b)!)[0];

/** The workspace's cycle: created, first commit, PR opened, merged. Undefined without links or any PR. */
export function cycleRow(links: WorkspaceLinks | undefined): CycleRow | undefined {
  if (!links) return undefined;
  const prs = links.repos.flatMap((r) => r.prs).filter((p) => p.state !== "closed");

  if (!prs.length) return undefined;
  const row: CycleRow = { ws: links.ws, items: links.items.map((i) => i.id) };
  const created = links.created;
  const firstCommit = earliest(prs.map((p) => p.firstCommitAt));
  const opened = earliest(prs.map((p) => p.createdAt));
  const merged = prs.every((p) => p.state === "merged" && ms(p.mergedAt) !== undefined) ? prs.map((p) => p.mergedAt).sort((a, b) => ms(b)! - ms(a)!)[0] : undefined;

  if (created) row.createdAt = created;

  if (firstCommit) row.firstCommitAt = firstCommit;

  if (opened) row.prOpenedAt = opened;

  if (merged) row.mergedAt = merged;

  for (const [key, from, to] of [
    ["toFirstCommitMs", created, firstCommit],
    ["toPrMs", firstCommit ?? created, opened],
    ["toMergeMs", opened, merged],
    ["totalMs", created, merged],
  ] as const) {
    const d = between(from, to);

    if (d !== undefined) row[key] = d;
  }

  return row;
}

/** Means over the rows that have the value: `n` of them, and their mean in ms. */
export interface Mean {
  n: number;
  meanMs: number;
}

export function meanOf(values: readonly (number | undefined)[]): Mean | undefined {
  const v = values.filter((x): x is number => x !== undefined);

  return v.length ? { n: v.length, meanMs: v.reduce((a, b) => a + b, 0) / v.length } : undefined;
}
