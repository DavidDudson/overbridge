import { Action, Keyset, legendOf } from "./keys";
import { ago, duration } from "./history-report";
import { dropCandidates, latestPanels, type ReviewerMetrics, reviewerMetrics, type ReviewFilter, type WsReview } from "./review-metrics";
import { VIEW_CHROME } from "./perf-views";
import { REVIEW_RUNS_DEFAULT, REVIEWERS_DEFAULT } from "./stats-defaults";
import { type Column, ColumnKind, markCell, type SortState, sortRows, sortTitle } from "./table-sort";
import { bold, boxBottom, boxRow, boxTop, colorize, dim, fit, inverse } from "./term";

/** The Stats tab's Mob review view: each reviewer's metrics, and the recent panels with their findings. Pure rows and renderers. */

/** What the view shows: one row per reviewer, or one per recent panel. */
export type ReviewMode = "reviewers" | "runs";

export interface ReviewViewState {
  mode: ReviewMode;
  /** The column sort, or none for the view's default order. */
  sort: SortState | undefined;
  repo?: string;
  ws?: string;
}

/** The reviewer rows' columns: what the header cells are and how each sorts. A reviewer with no value for one sorts last. */
export const REVIEWER_COLUMNS: readonly Column<ReviewerMetrics>[] = [
  { id: "reviewer", label: "reviewer", kind: ColumnKind.String, value: (r) => r.name },
  { id: "runs", label: "runs", kind: ColumnKind.Count, value: (r) => r.runs },
  { id: "fail", label: "fail", kind: ColumnKind.Count, value: (r) => r.failed },
  { id: "skip", label: "skip", kind: ColumnKind.Number, value: (r) => r.skippedRate },
  { id: "found", label: "found", kind: ColumnKind.Count, value: (r) => r.foundTotal },
  { id: "/run", label: "/run", kind: ColumnKind.Number, value: (r) => r.perRun },
  { id: "fixed", label: "fixed", kind: ColumnKind.Number, value: (r) => r.fixedRate },
  { id: "dup", label: "dup", kind: ColumnKind.Number, value: (r) => r.duplicateRate },
  { id: "median", label: "median", kind: ColumnKind.Duration, value: (r) => r.medianMs },
  { id: "p95", label: "p95", kind: ColumnKind.Duration, value: (r) => r.p95Ms },
  { id: "total", label: "total", kind: ColumnKind.Duration, value: (r) => r.totalMs },
  { id: "use/min", label: "use/min", kind: ColumnKind.Number, value: (r) => r.usefulPerMin },
  { id: "use/$", label: "use/$", kind: ColumnKind.Number, value: (r) => r.usefulPerUsd },
  { id: "cost", label: "cost", kind: ColumnKind.Number, value: (r) => r.costUsd },
];

/** How many findings, kept findings and fixed findings a panel has, and how many reviewers failed. */
function runCounts(rec: WsReview["record"]) {
  const sum = (f: (t: WsReview["record"]["reviewers"][number]) => number) => rec.reviewers.reduce((n, t) => n + f(t), 0);

  return {
    found: sum((t) => t.found.changeRequested + t.found.nit + t.found.future),
    kept: sum((t) => t.kept.changeRequested + t.kept.nit + t.kept.future),
    fixed: sum((t) => t.findings?.filter((f) => f.outcome === "fixed").length ?? 0),
    failed: rec.reviewers.filter((t) => t.status === "failed" || t.status === "timed-out").length,
  };
}

/** The panel rows' columns. `ago` sorts by time, so its first press lists the newest first. */
export const RUN_COLUMNS: readonly Column<WsReview>[] = [
  { id: "ago", label: "ago", kind: ColumnKind.Duration, startsAsc: true, value: (r) => -r.record.at },
  { id: "status", label: "status", kind: ColumnKind.String, value: (r) => r.record.status ?? "ok" },
  { id: "trigger", label: "trigger", kind: ColumnKind.String, value: (r) => r.record.trigger ?? "?" },
  { id: "repo", label: "repo", kind: ColumnKind.String, value: (r) => r.record.repo ?? "?" },
  { id: "branch", label: "branch", kind: ColumnKind.String, value: (r) => r.record.branch ?? "" },
  { id: "rev", label: "rev", kind: ColumnKind.Count, value: (r) => r.record.reviewers.length },
  { id: "found", label: "found", kind: ColumnKind.Count, value: (r) => runCounts(r.record).found },
  { id: "kept", label: "kept", kind: ColumnKind.Count, value: (r) => runCounts(r.record).kept },
  { id: "fixed", label: "fixed", kind: ColumnKind.Count, value: (r) => runCounts(r.record).fixed },
  { id: "wall", label: "wall", kind: ColumnKind.Duration, value: (r) => r.record.wallMs },
];

/** The columns `s` steps through, per mode. */
export const REVIEW_PRESETS: Record<ReviewMode, readonly string[]> = { reviewers: ["use/min", "runs", "found", "p95", "cost"], runs: ["ago", "found", "kept", "fixed", "wall"] };

/** The sort each mode starts in: the slowest reviewer (p95), the slowest panel (wall). */
export const REVIEW_DEFAULTS: Record<ReviewMode, SortState> = { reviewers: REVIEWERS_DEFAULT, runs: REVIEW_RUNS_DEFAULT };

/** The reviewers for the filter, ordered by `sort`; equal rows go by name. */
export function reviewerList(reviews: readonly WsReview[], f: ReviewFilter, sort: SortState | undefined = REVIEW_DEFAULTS.reviewers): ReviewerMetrics[] {
  return sortRows(reviewerMetrics(latestPanels(reviews, f)).toSorted((a, b) => a.name.localeCompare(b.name)), REVIEWER_COLUMNS, sort);
}

/** The panels for the filter, newest first unless `sort` says otherwise. */
export const runList = (reviews: readonly WsReview[], f: ReviewFilter, sort?: SortState): WsReview[] => sortRows(latestPanels(reviews, f).toSorted((a, b) => b.record.at - a.record.at), RUN_COLUMNS, sort);

/** The next value after `current` in `all`, with undefined (no filter) as the first stop. */
export function nextFilter(all: readonly string[], current: string | undefined): string | undefined {
  if (current === undefined) return all[0];
  const at = all.indexOf(current);

  return at < 0 || at + 1 >= all.length ? undefined : all[at + 1];
}

export interface FilterChoices {
  repos: string[];
  workspaces: string[];
}

/** The filter for a repo and a workspace, either of which may be unset. */
export function filterOf(repo: string | undefined, ws: string | undefined): ReviewFilter {
  const f: ReviewFilter = {};

  if (repo) f.repo = repo;

  if (ws) f.ws = ws;

  return f;
}

/** The view's state for the renderer. */
export function stateOf(mode: ReviewMode, sort: SortState | undefined, repo: string | undefined, ws: string | undefined): ReviewViewState {
  const s: ReviewViewState = { mode, sort };

  if (repo) s.repo = repo;

  if (ws) s.ws = ws;

  return s;
}

/** The repos and workspaces that have panels, sorted. */
export const filterChoices = (reviews: readonly WsReview[]): FilterChoices => ({
  repos: [...new Set(reviews.flatMap((r) => (r.record.repo ? [r.record.repo] : [])))].sort(),
  workspaces: [...new Set(reviews.map((r) => r.ws))].sort(),
});

const pct = (x: number | undefined) => (x === undefined ? "—" : `${Math.round(100 * x)}%`);

const num = (x: number | undefined) => (x === undefined ? "—" : x.toFixed(1));

/** One reviewer as a screen row. */
function reviewerLine(r: ReviewerMetrics): string {
  return `${r.name.slice(0, 22).padEnd(22)} ${String(r.runs).padStart(4)} ${String(r.failed).padStart(4)} ${pct(r.skippedRate).padStart(5)} ${String(r.foundTotal).padStart(5)} ${num(r.perRun).padStart(5)} ${pct(r.fixedRate).padStart(5)} ${pct(r.duplicateRate).padStart(5)} ${duration(r.medianMs ?? 0).padStart(7)} ${duration(r.p95Ms ?? 0).padStart(7)} ${duration(r.totalMs).padStart(7)} ${num(r.usefulPerMin).padStart(7)} ${num(r.usefulPerUsd).padStart(7)} ${r.costUsd === undefined ? "—".padStart(6) : `$${r.costUsd.toFixed(2)}`.padStart(6)}`;
}

const reviewerHead = (state: SortState | undefined) => {
  const m = (label: string, width: number, id: string, left = false) => markCell(left ? label.padEnd(width) : label.padStart(width), label, state, id);

  return [m("reviewer", 22, "reviewer", true), m("runs", 4, "runs"), m("fail", 4, "fail"), m("skip", 5, "skip"), m("found", 5, "found"), m("/run", 5, "/run"), m("fixed", 5, "fixed"), m("dup", 5, "dup"), m("median", 7, "median"), m("p95", 7, "p95"), m("total", 7, "total"), m("use/min", 7, "use/min"), m("use/$", 7, "use/$"), m("cost", 6, "cost")].join(" ");
};

const runHead = (state: SortState | undefined) => {
  const m = (label: string, width: number, id: string, left = false) => markCell(left ? label.padEnd(width) : label.padStart(width), label, state, id);

  // the counts follow the branch as `rev` (a space and 3 wide, then " rev "), then each count (4 wide) and its word
  return `${m("ago", 4, "ago")} ${m("status", 7, "status", true)} ${m("trigger", 9, "trigger", true)} ${m("repo", 16, "repo", true)} ${m("branch", 26, "branch", true)}${m("rev", 4, "rev")}     ${m("found", 11, "found", true)}${m("kept", 10, "kept", true)}${m("fixed", 10, "fixed", true)}  ${m("wall", 6, "wall", true)}`;
};

/** One panel as a screen row. */
export function runLine(r: WsReview, now: number): string {
  const rec = r.record;
  const { found, kept, fixed, failed } = runCounts(rec);

  return `${ago(now - rec.at).padStart(4)} ${(rec.status ?? "ok").padEnd(7)} ${(rec.trigger ?? "?").padEnd(9)} ${(rec.repo ?? "?").slice(0, 16).padEnd(16)} ${(rec.branch ?? "").slice(0, 26).padEnd(26)} ${String(rec.reviewers.length).padStart(3)} rev ${String(found).padStart(4)} found ${String(kept).padStart(4)} kept ${String(fixed).padStart(4)} fixed${failed ? ` ${failed} failed` : ""}${rec.wallMs === undefined ? "" : `  ${duration(rec.wallMs)}`}`;
}

type ReviewRows = { kind: "reviewers"; rows: readonly ReviewerMetrics[] } | { kind: "review runs"; rows: readonly WsReview[] };

/** What the Mob review view draws: the list and its selection, the window it scrolls in, and the labels around it. */
export interface MobReviewScreen {
  list: ReviewRows;
  selected: number;
  offset: number;
  height: number;
  width: number;
  windowLabel: string;
  state: ReviewViewState;
  message?: string;
  now?: number;
}

function mobTitle(kind: ReviewRows["kind"], windowLabel: string, state: ReviewViewState, columns: readonly Column<never>[]): string {
  const scope = [state.repo ? `repo ${state.repo}` : "", state.ws ? `ws ${state.ws}` : ""].filter(Boolean).join(", ");

  return `Mob review · ${windowLabel} · ${kind}${scope ? ` · ${scope}` : ""} · ${sortTitle(state.sort, columns) || "default order"}`;
}

/** The list rows in view, padded to `body` rows; an empty list says why. */
function listRows(lines: readonly string[], selected: number, offset: number, body: number, inner: number): string[] {
  const rows: string[] = [];

  for (const [i, line] of lines.slice(offset, offset + body).entries()) {
    const text = fit(line, inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = Math.min(lines.length - offset, body); i < body; i++) rows.push(boxRow(lines.length === 0 && i === 0 ? dim(fit("no mob-review panels yet: ship-pr and review-pr record each run", inner)) : fit("", inner)));

  return rows;
}

const mobLegend = (kind: ReviewRows["kind"]): string => `${legendOf(Keyset.perfReviews, { [Action.Sort]: "order", [Action.Source]: "repo", [Action.Enter]: kind === "reviewers" ? "runs" : "reviewers", [Action.Refresh]: "reload" })}   w window   b workspace`;

const mobFooter = (list: ReviewRows): string => (list.kind === "reviewers" ? `${list.rows.length} reviewer${list.rows.length === 1 ? "" : "s"}, ${dropCandidates(list.rows).length} to drop` : `${list.rows.length} panel${list.rows.length === 1 ? "" : "s"}`);

/** The Mob review view as screen rows. The selected row's detail (a reviewer's verdict, or a panel's findings) shows below. */
export function renderMobReview(screen: MobReviewScreen): string[] {
  const { list, selected, offset, width, windowLabel, state, message = "", now = Date.now() } = screen;
  const inner = width - 4;
  const body = Math.max(1, screen.height - VIEW_CHROME);
  const sort = state.sort;
  const columns: readonly Column<never>[] = list.kind === "reviewers" ? REVIEWER_COLUMNS : RUN_COLUMNS;
  const head = list.kind === "reviewers" ? reviewerHead(sort) : runHead(sort);
  const lines = list.kind === "reviewers" ? list.rows.map(reviewerLine) : list.rows.map((r) => runLine(r, now));

  return [
    boxTop(mobTitle(list.kind, windowLabel, state, columns), width),
    boxRow(dim(fit(head, inner))),
    ...listRows(lines, selected, offset, body, inner),
    ...detailLines(list, selected, inner).map((l) => boxRow(l)),
    boxRow(message ? bold(fit(message, inner)) : dim(fit(mobLegend(list.kind), inner))),
    boxBottom(width, mobFooter(list)),
  ];
}

const VERDICT_TEXT: Partial<Record<NonNullable<ReviewerMetrics["verdict"]>, string>> = { "never-finds": "found nothing in", "only-duplicates": "only duplicates in" };

function reviewerDetail(r: ReviewerMetrics | undefined, inner: number): string[] {
  if (!r) return [fit("", inner), fit("", inner), fit("", inner)];

  const lead = r.verdict && VERDICT_TEXT[r.verdict];
  const verdict = lead ? colorize(`${lead} ${r.runs} runs: a candidate for review.exclude`, "red") : "";

  return [fit(`found    ${r.found.changeRequested} change-requested, ${r.found.nit} nit, ${r.found.future} future; ${r.kept} kept, ${r.useful} useful; hit rate ${pct(r.hitRate)}`, inner), fit(`time     ${duration(r.totalMs)} total, median ${duration(r.medianMs ?? 0)}, p95 ${duration(r.p95Ms ?? 0)}`, inner), fit(verdict, inner)];
}

function runDetail(rec: WsReview["record"] | undefined, inner: number): string[] {
  const findings = rec?.reviewers.flatMap((t) => (t.findings ?? []).filter((f) => f.outcome !== "duplicate").map((f) => `${t.name}: ${f.severity} ${f.file}:${f.line} ${f.summary} [${f.outcome}]`)) ?? [];
  const skipped = rec?.skippedWhy?.map((s) => `${s.name} (${s.reason})`).join(", ");

  return [fit(rec ? `panel    ${rec.panel ?? "?"}${rec.codeReview === false ? "" : " + code-review"}; skipped: ${skipped || "none"}` : "", inner), fit(findings[0] ?? "", inner), fit(findings[1] ?? "", inner)];
}

/** Three rows under the list. */
function detailLines(list: ReviewRows, selected: number, inner: number): string[] {
  return list.kind === "reviewers" ? reviewerDetail(list.rows[selected], inner) : runDetail(list.rows[selected]?.record, inner);
}
