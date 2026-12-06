import type { FindingRecord, ReviewerTally, ReviewRecord } from "./history";
import { ranPanel, reviewStats } from "./review-stats";

/**
 * Per-reviewer metrics over mob-review records, for `overbridge review stats`, the Stats tab's Mob review view and the export. Pure:
 * records in, rows out. A record from before findings were kept has only counts, so its fixed and duplicate rates are left out of the
 * reviewer's rates rather than guessed.
 */

/** The panels kept in a window's cached Stats view: the newest, so perf.json stays small. */
export const REVIEW_CACHE_PANELS = 300;

/** A review record with the workspace it was written in. */
export interface WsReview {
  ws: string;
  record: ReviewRecord;
}

export interface ReviewFilter {
  /** Records at or after this epoch ms. */
  since?: number;
  repo?: string;
  ws?: string;
}

/** Nearest-rank percentile of `values` (any order); undefined with none. */
export function percentile(values: readonly number[], p: number): number | undefined {
  if (values.length === 0) return undefined;
  const sorted = values.toSorted((a, b) => a - b);

  return sorted[Math.min(sorted.length - 1, Math.max(0, Math.ceil((p / 100) * sorted.length) - 1))];
}

/** The newest record per reviewed tree (a rerun replaces the earlier aggregate) among the panels that ran, after the filter. */
export function latestPanels(all: readonly WsReview[], f: ReviewFilter = {}): WsReview[] {
  const kept = all.filter((r) => ranPanel(r.record) && r.record.at >= (f.since ?? 0) && (f.repo === undefined || r.record.repo === f.repo) && (f.ws === undefined || r.ws === f.ws));

  return [...new Map(kept.toSorted((a, b) => a.record.at - b.record.at).map((r, i) => [r.record.tree ? `${r.record.repo ?? ""}:${r.record.tree}` : `#${i}`, r])).values()];
}

export interface ReviewerMetrics {
  name: string;
  /** Panels where it returned a result in its lane. */
  runs: number;
  /** Chosen, but no usable result or timed out. */
  failed: number;
  /** Left out by its guard, or it said `inScope:false`. */
  skipped: number;
  /** skipped / (runs + failed + skipped). */
  skippedRate: number;
  totalMs: number;
  medianMs?: number;
  p95Ms?: number;
  /** Findings it reported before the aggregate's filters, by severity. */
  found: { changeRequested: number; nit: number; future: number };
  foundTotal: number;
  /** Findings per run. */
  perRun: number;
  /** Runs with at least one finding / runs. */
  hitRate: number;
  /** Findings that survived the filters. */
  kept: number;
  /** Of the findings whose outcome is known: the share the apply step fixed, and the share the aggregate dropped as duplicates. Undefined with no outcome data. */
  fixedRate?: number;
  duplicateRate?: number;
  /** Findings not dropped as duplicates, not skipped and not contradicted. */
  useful: number;
  /** Useful findings per minute of its wall time, and per dollar; undefined with no time or no cost. */
  usefulPerMin?: number;
  usefulPerUsd?: number;
  costUsd?: number;
  /** Ran at least `NEVER_MIN_RUNS` times and found nothing, or found only what was dropped as a duplicate. */
  verdict?: "never-finds" | "only-duplicates";
}

/** A reviewer needs this many runs before it is called useless. */
export const NEVER_MIN_RUNS = 5;

const DROPPED = new Set(["duplicate", "copilot-duplicate", "style-dropped"]);

const total = (c: { changeRequested: number; nit: number; future: number }) => c.changeRequested + c.nit + c.future;

interface Acc {
  runs: number;
  failed: number;
  skipped: number;
  durations: number[];
  found: { changeRequested: number; nit: number; future: number };
  hits: number;
  kept: number;
  outcomes: FindingRecord[];
  withOutcomes: number;
  costUsd?: number;
}

const blank = (): Acc => ({ runs: 0, failed: 0, skipped: 0, durations: [], found: { changeRequested: 0, nit: 0, future: 0 }, hits: 0, kept: 0, outcomes: [], withOutcomes: 0 });

function addTally(a: Acc, t: ReviewerTally): void {
  if (t.status === "failed" || t.status === "timed-out") {
    a.failed += 1;

    return;
  }

  if (t.status === "skipped" || !t.inScope) {
    a.skipped += 1;

    return;
  }

  a.runs += 1;
  a.found.changeRequested += t.found.changeRequested;
  a.found.nit += t.found.nit;
  a.found.future += t.found.future;
  a.kept += total(t.kept);

  if (total(t.found) > 0) a.hits += 1;

  if (t.ms !== undefined) a.durations.push(t.ms);

  if (t.costUsd !== undefined) a.costUsd = (a.costUsd ?? 0) + t.costUsd;

  if (t.findings) {
    a.outcomes.push(...t.findings);
    a.withOutcomes += 1;
  }
}

/** One row per reviewer, most useful findings per minute first (those with no time last), then by name. */
export function reviewerMetrics(panels: readonly WsReview[]): ReviewerMetrics[] {
  const by = new Map<string, Acc>();
  const acc = (name: string) => by.get(name) ?? by.set(name, blank()).get(name)!;

  for (const { record } of panels) {
    for (const t of record.reviewers) addTally(acc(t.name), t);

    // a persona the plan left out has no tally: its guard said no
    const tallied = new Set(record.reviewers.map((t) => t.name));

    for (const name of record.skipped) if (!tallied.has(name)) acc(name).skipped += 1;
  }

  const rows = [...by.entries()].map(([name, a]): ReviewerMetrics => {
    const known = a.outcomes;
    const fixed = known.filter((f) => f.outcome === "fixed").length;
    const dropped = known.filter((f) => DROPPED.has(f.outcome)).length;
    const useful = known.length > 0 ? known.filter((f) => !DROPPED.has(f.outcome) && f.outcome !== "skipped" && f.outcome !== "contradicted").length : a.kept;
    const totalMs = a.durations.reduce((x, y) => x + y, 0);
    const foundTotal = total(a.found);
    const offered = a.runs + a.failed + a.skipped;

    const row: ReviewerMetrics = { name, runs: a.runs, failed: a.failed, skipped: a.skipped, skippedRate: offered ? a.skipped / offered : 0, totalMs, found: a.found, foundTotal, perRun: a.runs ? foundTotal / a.runs : 0, hitRate: a.runs ? a.hits / a.runs : 0, kept: a.kept, useful };
    const median = percentile(a.durations, 50);
    const p95 = percentile(a.durations, 95);

    if (median !== undefined) row.medianMs = median;

    if (p95 !== undefined) row.p95Ms = p95;

    if (known.length > 0) {
      row.fixedRate = fixed / known.length;
      row.duplicateRate = dropped / known.length;
    }

    if (totalMs > 0) row.usefulPerMin = useful / (totalMs / 60_000);

    if (a.costUsd !== undefined) {
      row.costUsd = a.costUsd;

      if (a.costUsd > 0) row.usefulPerUsd = useful / a.costUsd;
    }

    if (a.runs >= NEVER_MIN_RUNS) {
      if (foundTotal === 0) row.verdict = "never-finds";
      else if (known.length > 0 && known.every((f) => DROPPED.has(f.outcome))) row.verdict = "only-duplicates";
    }

    return row;
  });

  return rows.toSorted((a, b) => (b.usefulPerMin ?? -1) - (a.usefulPerMin ?? -1) || b.runs - a.runs || a.name.localeCompare(b.name));
}

/** The reviewers worth dropping from `review.personas` or adding to `review.exclude`. `code-review` is listed too: it is a reviewer like the rest. */
export const dropCandidates = (rows: readonly ReviewerMetrics[]): ReviewerMetrics[] => rows.filter((r) => r.verdict !== undefined);

const pct = (x: number | undefined) => (x === undefined ? "—" : `${Math.round(100 * x)}%`);

const dur = (ms: number | undefined) => (ms === undefined ? "—" : ms < 60_000 ? `${Math.round(ms / 1000)}s` : `${(ms / 60_000).toFixed(1)}m`);

const num = (x: number | undefined, digits = 1) => (x === undefined ? "—" : x.toFixed(digits));

/** The rows as a text table. */
export function renderMetrics(rows: readonly ReviewerMetrics[]): string[] {
  const head = ["Reviewer", "Runs", "Fail", "Skip", "Found", "/run", "CR", "Nit", "Fut", "Fixed", "Dup", "Median", "p95", "Total", "Useful/min", "Useful/$", "Cost"];

  const body = rows.map((r) => [r.name, String(r.runs), String(r.failed), pct(r.skippedRate), String(r.foundTotal), num(r.perRun), String(r.found.changeRequested), String(r.found.nit), String(r.found.future), pct(r.fixedRate), pct(r.duplicateRate), dur(r.medianMs), dur(r.p95Ms), dur(r.totalMs), num(r.usefulPerMin), num(r.usefulPerUsd), r.costUsd === undefined ? "—" : `$${r.costUsd.toFixed(2)}`]);
  const widths = head.map((h, i) => Math.max(h.length, ...body.map((b) => b[i]?.length ?? 0)));
  const line = (cells: string[]) => cells.map((c, i) => (i === 0 ? c.padEnd(widths[i] ?? 0) : c.padStart(widths[i] ?? 0))).join("  ");
  const out = [line(head), ...body.map(line)];
  const drop = dropCandidates(rows);

  if (drop.length) {
    out.push("", "Candidates to drop (review.exclude):", ...drop.map((r) => `  ${r.name}: ${r.verdict === "never-finds" ? `found nothing in ${r.runs} runs` : `only duplicates in ${r.runs} runs`}`));
  }

  return out;
}

export interface StatsReport {
  days: number;
  panels: number;
  reused: number;
  failedPanels: number;
  meanPanelSize: number;
  reviewers: ReviewerMetrics[];
  drop: string[];
}

/** `review stats` and `history --by reviews`: the report for the records in the filter, as JSON or text. */
export function statsReport(all: readonly WsReview[], days: number, filter: ReviewFilter = {}, json = false): string {
  const panels = latestPanels(all, filter);
  const inScope = all.filter((r) => r.record.at >= (filter.since ?? 0) && (filter.repo === undefined || r.record.repo === filter.repo) && (filter.ws === undefined || r.ws === filter.ws));
  const base = reviewStats(inScope.map((r) => r.record));
  const reviewers = reviewerMetrics(panels);
  const report: StatsReport = { days, panels: base.panels, reused: base.reused, failedPanels: base.failedPanels, meanPanelSize: base.meanPanelSize, reviewers, drop: dropCandidates(reviewers).map((r) => r.name) };

  if (json) return JSON.stringify(report, null, 2);

  if (base.panels === 0) return `No mob-review panels recorded in the last ${days} days.`;

  const head = `${base.panels} panels in the last ${days} days, ${base.meanPanelSize.toFixed(1)} reviewers per panel on average${base.reused ? `, ${base.reused} skipped as already reviewed` : ""}${base.failedPanels ? `, ${base.failedPanels} failed` : ""}.`;

  return [head, "", ...renderMetrics(reviewers)].join("\n");
}
