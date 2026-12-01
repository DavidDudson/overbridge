import type { ReviewRecord, ReviewerTally, SeverityCounts } from "./history";

/**
 * `overbridge review stats`: what each mob-review reviewer found over a window, from the `review` records
 * `overbridge review aggregate` appends to each workspace's history. Pure: records in, rows and text out.
 */

/** The parts of a saved `review plan` the record keeps. */
export interface PlanFacts {
  scope?: { branch?: string; head?: string; tree?: string };
  size?: { lines?: number };
  pr?: { number?: number } | null;
  skipped?: { name: string }[];
}

/** What a mob-review panel left to fix: change-requested findings and nits after the aggregate's filters, not future ones. */
export const findingsToFix = (r: Pick<ReviewRecord, "reviewers">): number => r.reviewers.reduce((n, t) => n + t.kept.changeRequested + t.kept.nit, 0);

/** The history record for one aggregated panel. */
export function reviewRecord(plan: PlanFacts | undefined, tally: readonly ReviewerTally[], own: boolean, at: number, repo: string | undefined): ReviewRecord {
  const record: ReviewRecord = { kind: "review", at, own, reviewers: [...tally], skipped: (plan?.skipped ?? []).map((s) => s.name) };
  const { branch, head, tree } = plan?.scope ?? {};
  const pr = plan?.pr?.number;
  const lines = plan?.size?.lines;

  if (repo !== undefined) {
    record.repo = repo;
  }

  if (branch !== undefined) {
    record.branch = branch;
  }

  if (head !== undefined) {
    record.head = head;
  }

  if (tree !== undefined) {
    record.tree = tree;
  }

  if (pr !== undefined) {
    record.pr = pr;
  }

  if (lines !== undefined) {
    record.lines = lines;
  }

  return record;
}

export interface ReviewerRow {
  name: string;
  /** Panels it ran in. */
  runs: number;
  /** Runs where it said the diff was in its lane. */
  inScopeRuns: number;
  /** Runs with at least one finding. */
  hits: number;
  found: SeverityCounts;
  kept: SeverityCounts;
  /** Panels whose guard left it out. */
  skipped: number;
}

export interface ReviewStats {
  panels: number;
  /** Reviewers per panel, `code-review` included. */
  meanPanelSize: number;
  rows: ReviewerRow[];
}

const zero = (): SeverityCounts => ({ changeRequested: 0, nit: 0, future: 0 });

const add = (a: SeverityCounts, b: SeverityCounts): SeverityCounts => ({ changeRequested: a.changeRequested + b.changeRequested, nit: a.nit + b.nit, future: a.future + b.future });

const total = (c: SeverityCounts) => c.changeRequested + c.nit + c.future;

/** The newest record per reviewed tree (a rerun replaces the earlier aggregate), then counts per reviewer, most runs first. */
export function reviewStats(records: readonly ReviewRecord[]): ReviewStats {
  const latest = [...new Map(records.toSorted((a, b) => a.at - b.at).map((r, i) => [r.tree ? `${r.repo ?? ""}:${r.tree}` : `#${i}`, r])).values()];
  const byName = new Map<string, ReviewerRow>();
  const row = (name: string): ReviewerRow => byName.get(name) ?? { name, runs: 0, inScopeRuns: 0, hits: 0, found: zero(), kept: zero(), skipped: 0 };

  for (const r of latest) {
    for (const t of r.reviewers) {
      const cur = row(t.name);
      byName.set(t.name, { ...cur, runs: cur.runs + 1, inScopeRuns: cur.inScopeRuns + (t.inScope ? 1 : 0), hits: cur.hits + (total(t.found) > 0 ? 1 : 0), found: add(cur.found, t.found), kept: add(cur.kept, t.kept) });
    }

    for (const name of r.skipped) {
      const cur = row(name);
      byName.set(name, { ...cur, skipped: cur.skipped + 1 });
    }
  }

  const sizes = latest.map((r) => r.reviewers.length);

  return {
    panels: latest.length,
    meanPanelSize: sizes.length ? sizes.reduce((a, b) => a + b, 0) / sizes.length : 0,
    rows: [...byName.values()].toSorted((a, b) => b.runs - a.runs || a.name.localeCompare(b.name)),
  };
}

const pct = (n: number, of: number) => (of === 0 ? "—" : `${Math.round((100 * n) / of)}%`);

/** The stats as a text table. */
export function renderReviewStats(stats: ReviewStats, days: number): string {
  if (stats.panels === 0) {
    return `No mob-review panels recorded in the last ${days} days.`;
  }

  const head = ["Reviewer", "Runs", "Skipped", "Hit", "CR", "Nit", "Future", "Kept"];

  const rows = stats.rows.map((r) => [r.name, String(r.runs), String(r.skipped), pct(r.hits, r.runs), String(r.found.changeRequested), String(r.found.nit), String(r.found.future), String(total(r.kept))]);
  const widths = head.map((h, i) => Math.max(h.length, ...rows.map((r) => r[i]?.length ?? 0)));
  const line = (cells: string[]) => cells.map((c, i) => (i === 0 ? c.padEnd(widths[i] ?? 0) : c.padStart(widths[i] ?? 0))).join("  ");

  return [`${stats.panels} panels in the last ${days} days, ${stats.meanPanelSize.toFixed(1)} reviewers per panel on average.`, "", line(head), ...rows.map(line)].join("\n");
}
