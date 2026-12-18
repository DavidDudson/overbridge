import type { FindingOutcome, ReviewOutcomeRecord, ReviewRecord, ReviewerTally, ReviewRunStatus, ReviewTrigger, SeverityCounts } from "./history";
import type { OutcomeSets } from "./review-summary";

/**
 * `overbridge review stats`: what each mob-review reviewer found over a window, from the `review` records
 * `overbridge review aggregate` appends to each workspace's history. Pure: records in, rows and text out.
 */

/** The parts of a saved `review plan` the record keeps. */
export interface PlanFacts {
  scope?: { branch?: string; head?: string; tree?: string; base?: string };
  size?: { lines?: number };
  pr?: { number?: number } | null;
  skipped?: { name: string; reason?: string }[];
  trigger?: ReviewTrigger;
  startedAt?: number;
  codeReview?: boolean;
  panel?: string;
  personas?: { name: string }[];
}

/** What a mob-review panel left to fix: change-requested findings and nits after the aggregate's filters, not future ones. */
export const findingsToFix = (r: Pick<ReviewRecord, "reviewers">): number => r.reviewers.reduce((n, t) => n + t.kept.changeRequested + t.kept.nit, 0);

/** Who the panel ran for, when, and what became of it. */
export interface ReviewRecordMeta {
  own: boolean;
  at: number;
  repo?: string | undefined;
  status?: ReviewRunStatus | undefined;
}

/** Copy the fields of `fields` that are set onto `record`. */
function assignDefined(record: ReviewRecord, fields: Partial<ReviewRecord>): void {
  Object.assign(record, Object.fromEntries(Object.entries(fields).filter(([, v]) => v !== undefined)));
}

const nonEmpty = <T>(v: T | undefined): T | undefined => (v ? v : undefined);

/** Where the panel ran: repo, branch, head, tree, PR and size. */
const identityFields = (plan: PlanFacts | undefined, repo: string | undefined): Partial<ReviewRecord> => ({ repo, branch: plan?.scope?.branch, head: plan?.scope?.head, tree: plan?.scope?.tree, pr: plan?.pr?.number, lines: plan?.size?.lines });

/** The second-generation record: absent on a plan from before it was kept. */
function runFields(plan: PlanFacts | undefined, at: number): Partial<ReviewRecord> {
  const started = plan?.startedAt;
  const { branch, head } = plan?.scope ?? {};

  return {
    base: plan?.scope?.base,
    trigger: nonEmpty(plan?.trigger),
    startedAt: started,
    wallMs: started === undefined ? undefined : Math.max(0, at - started),
    run: started === undefined ? undefined : runId(started, branch, head),
    skippedWhy: plan?.skipped?.length ? plan.skipped.map((s) => ({ name: s.name, reason: (s.reason ?? "").slice(0, 120) })) : undefined,
    codeReview: plan?.codeReview,
    panel: nonEmpty(plan?.panel),
  };
}

/** The history record for one aggregated panel. */
export function reviewRecord(plan: PlanFacts | undefined, tally: readonly ReviewerTally[], meta: ReviewRecordMeta): ReviewRecord {
  const record: ReviewRecord = { kind: "review", at: meta.at, own: meta.own, reviewers: [...tally], skipped: (plan?.skipped ?? []).map((s) => s.name) };

  assignDefined(record, identityFields(plan, meta.repo));
  assignDefined(record, runFields(plan, meta.at));
  record.status = meta.status ?? panelStatus(record.reviewers);

  return record;
}

/** The `review-outcome` record for the ids named in `sets`; throws on an id the panel did not report. */
export function outcomeRecord(run: string, known: ReadonlySet<string>, sets: OutcomeSets, at: number): ReviewOutcomeRecord {
  const outcomes: ReviewOutcomeRecord["outcomes"] = [];
  const named: [FindingOutcome, string[] | undefined][] = [["fixed", sets.fixed], ["skipped", sets.skipped], ["confirmed", sets.confirmed], ["contradicted", sets.contradicted]];

  for (const [outcome, ids] of named) {
    for (const id of ids ?? []) {
      if (!known.has(id)) throw new Error(`no finding ${id} in this panel`);
      outcomes.push({ id, outcome });
    }
  }

  return { kind: "review-outcome", at, run, outcomes };
}

/** One id per plan: when it started, on which branch and head. */
export const runId = (startedAt: number, branch: string | undefined, head: string | undefined): string => `${startedAt.toString(36)}-${(head ?? branch ?? "x").slice(0, 7)}`;

/** A panel is `ok` while at least one reviewer returned a result; every reviewer failing is `failed`; none at all is `skipped`. */
export function panelStatus(reviewers: readonly ReviewerTally[]): ReviewRunStatus {
  const ran = reviewers.filter((t) => (t.status ?? "ok") !== "skipped");

  if (ran.length === 0) return reviewers.length === 0 ? "skipped" : "ok";

  return ran.some((t) => (t.status ?? "ok") === "ok") ? "ok" : (ran[0]?.status ?? "failed");
}

/** A panel that actually reviewed the tree: a reused mark or a skipped run says nothing about the reviewers. */
export const ranPanel = (r: Pick<ReviewRecord, "status">): boolean => r.status !== "mark-reused" && r.status !== "skipped";

interface ReviewerRow {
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
  /** Panels where it was chosen and returned nothing usable, or timed out. */
  failed: number;
}

export interface ReviewStats {
  panels: number;
  /** Runs that found the tree already marked reviewed, and runs that failed outright: counted apart, never a panel. */
  reused: number;
  failedPanels: number;
  /** Reviewers per panel, `code-review` included. */
  meanPanelSize: number;
  rows: ReviewerRow[];
}

const zero = (): SeverityCounts => ({ changeRequested: 0, nit: 0, future: 0 });

const add = (a: SeverityCounts, b: SeverityCounts): SeverityCounts => ({ changeRequested: a.changeRequested + b.changeRequested, nit: a.nit + b.nit, future: a.future + b.future });

const total = (c: SeverityCounts) => c.changeRequested + c.nit + c.future;

/** The newest record per reviewed tree (a rerun replaces the earlier aggregate), then counts per reviewer, most runs first. */
export function reviewStats(all: readonly ReviewRecord[]): ReviewStats {
  const records = all.filter(ranPanel);
  const reused = all.filter((r) => r.status === "mark-reused").length;
  const latest = [...new Map(records.toSorted((a, b) => a.at - b.at).map((r, i) => [r.tree ? `${r.repo ?? ""}:${r.tree}` : `#${i}`, r])).values()];
  const byName = new Map<string, ReviewerRow>();
  const row = (name: string): ReviewerRow => byName.get(name) ?? { name, runs: 0, inScopeRuns: 0, hits: 0, found: zero(), kept: zero(), skipped: 0, failed: 0 };

  for (const r of latest) {
    for (const t of r.reviewers) {
      const cur = row(t.name);

      if (t.status === "failed" || t.status === "timed-out") {
        byName.set(t.name, { ...cur, failed: cur.failed + 1 });
        continue;
      }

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
    reused,
    failedPanels: latest.filter((r) => r.status === "failed" || r.status === "timed-out").length,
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

  const head = ["Reviewer", "Runs", "Skipped", "Failed", "Hit", "CR", "Nit", "Future", "Kept"];

  const rows = stats.rows.map((r) => [r.name, String(r.runs), String(r.skipped), String(r.failed), pct(r.hits, r.runs), String(r.found.changeRequested), String(r.found.nit), String(r.found.future), String(total(r.kept))]);
  const widths = head.map((h, i) => Math.max(h.length, ...rows.map((r) => r[i]?.length ?? 0)));
  const line = (cells: string[]) => cells.map((c, i) => (i === 0 ? c.padEnd(widths[i] ?? 0) : c.padStart(widths[i] ?? 0))).join("  ");

  return [`${stats.panels} panels in the last ${days} days, ${stats.meanPanelSize.toFixed(1)} reviewers per panel on average${stats.reused ? `, ${stats.reused} skipped as already reviewed` : ""}${stats.failedPanels ? `, ${stats.failedPanels} failed` : ""}.`, "", line(head), ...rows.map(line)].join("\n");
}
