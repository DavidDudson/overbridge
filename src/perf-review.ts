import { Action, Keyset, legendOf } from "./keys";
import { ago, duration } from "./history-report";
import { dropCandidates, latestPanels, type ReviewerMetrics, reviewerMetrics, type ReviewFilter, type WsReview } from "./review-metrics";
import { VIEW_CHROME } from "./perf-views";
import { bold, boxBottom, boxRow, boxTop, colorize, dim, fit, inverse } from "./term";

/** The Stats tab's Mob review view: each reviewer's metrics, and the recent panels with their findings. Pure rows and renderers. */

export type ReviewSort = "useful/min" | "runs" | "found" | "p95" | "cost";

export const REVIEW_SORTS: readonly ReviewSort[] = ["useful/min", "runs", "found", "p95", "cost"];

/** What the view shows: one row per reviewer, or one per recent panel. */
export type ReviewMode = "reviewers" | "runs";

export interface ReviewViewState {
  mode: ReviewMode;
  sort: ReviewSort;
  repo?: string;
  ws?: string;
}

const key = (r: ReviewerMetrics, sort: ReviewSort): number => (sort === "runs" ? r.runs : sort === "found" ? r.foundTotal : sort === "p95" ? (r.p95Ms ?? -1) : sort === "cost" ? (r.costUsd ?? -1) : (r.usefulPerMin ?? -1));

/** The reviewers for the filter, ordered by `sort`. */
export function reviewerList(reviews: readonly WsReview[], f: ReviewFilter, sort: ReviewSort): ReviewerMetrics[] {
  return reviewerMetrics(latestPanels(reviews, f)).toSorted((a, b) => key(b, sort) - key(a, sort) || a.name.localeCompare(b.name));
}

/** The panels for the filter, newest first. */
export const runList = (reviews: readonly WsReview[], f: ReviewFilter): WsReview[] => latestPanels(reviews, f).toSorted((a, b) => b.record.at - a.record.at);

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
export function stateOf(mode: ReviewMode, sort: ReviewSort, repo: string | undefined, ws: string | undefined): ReviewViewState {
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
export function reviewerLine(r: ReviewerMetrics): string {
  return `${r.name.slice(0, 22).padEnd(22)} ${String(r.runs).padStart(4)} ${String(r.failed).padStart(4)} ${pct(r.skippedRate).padStart(5)} ${String(r.foundTotal).padStart(5)} ${num(r.perRun).padStart(5)} ${pct(r.fixedRate).padStart(5)} ${pct(r.duplicateRate).padStart(5)} ${duration(r.medianMs ?? 0).padStart(7)} ${duration(r.p95Ms ?? 0).padStart(7)} ${duration(r.totalMs).padStart(7)} ${num(r.usefulPerMin).padStart(7)} ${num(r.usefulPerUsd).padStart(7)} ${r.costUsd === undefined ? "—".padStart(6) : `$${r.costUsd.toFixed(2)}`.padStart(6)}`;
}

const REVIEWER_HEAD = `${"reviewer".padEnd(22)} ${"runs".padStart(4)} ${"fail".padStart(4)} ${"skip".padStart(5)} ${"found".padStart(5)} ${"/run".padStart(5)} ${"fixed".padStart(5)} ${"dup".padStart(5)} ${"median".padStart(7)} ${"p95".padStart(7)} ${"total".padStart(7)} ${"use/min".padStart(7)} ${"use/$".padStart(7)} ${"cost".padStart(6)}`;

/** One panel as a screen row. */
export function runLine(r: WsReview, now: number): string {
  const rec = r.record;
  const found = rec.reviewers.reduce((n, t) => n + t.found.changeRequested + t.found.nit + t.found.future, 0);
  const kept = rec.reviewers.reduce((n, t) => n + t.kept.changeRequested + t.kept.nit + t.kept.future, 0);
  const fixed = rec.reviewers.reduce((n, t) => n + (t.findings?.filter((f) => f.outcome === "fixed").length ?? 0), 0);
  const failed = rec.reviewers.filter((t) => t.status === "failed" || t.status === "timed-out").length;

  return `${ago(now - rec.at).padStart(4)} ${(rec.status ?? "ok").padEnd(7)} ${(rec.trigger ?? "?").padEnd(9)} ${(rec.repo ?? "?").slice(0, 16).padEnd(16)} ${(rec.branch ?? "").slice(0, 26).padEnd(26)} ${String(rec.reviewers.length).padStart(3)} rev ${String(found).padStart(4)} found ${String(kept).padStart(4)} kept ${String(fixed).padStart(4)} fixed${failed ? ` ${failed} failed` : ""}${rec.wallMs === undefined ? "" : `  ${duration(rec.wallMs)}`}`;
}

export type ReviewRows = { kind: "reviewers"; rows: readonly ReviewerMetrics[] } | { kind: "review runs"; rows: readonly WsReview[] };

/** The Mob review view as screen rows. The selected row's detail (a reviewer's verdict, or a panel's findings) shows below. */
export function renderMobReview(list: ReviewRows, selected: number, offset: number, height: number, width: number, windowLabel: string, state: ReviewViewState, message = "", now = Date.now()): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - VIEW_CHROME);
  const scope = [state.repo ? `repo ${state.repo}` : "", state.ws ? `ws ${state.ws}` : ""].filter(Boolean).join(", ");
  const rows: string[] = [boxTop(`Mob review · ${windowLabel} · ${list.kind}${scope ? ` · ${scope}` : ""} · by ${state.sort}`, width), boxRow(dim(fit(list.kind === "reviewers" ? REVIEWER_HEAD : `${"ago".padStart(4)} status  trigger   repo             branch`, inner)))];
  const lines = list.kind === "reviewers" ? list.rows.map(reviewerLine) : list.rows.map((r) => runLine(r, now));

  for (const [i, line] of lines.slice(offset, offset + body).entries()) {
    const text = fit(line, inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = Math.min(lines.length - offset, body); i < body; i++) rows.push(boxRow(lines.length === 0 && i === 0 ? dim(fit("no mob-review panels yet: ship-pr and review-pr record each run", inner)) : fit("", inner)));
  const detail = detailLines(list, selected, inner);

  for (const l of detail) rows.push(boxRow(l));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfReviews, { [Action.Sort]: "order", [Action.Source]: "repo", [Action.Enter]: list.kind === "reviewers" ? "runs" : "reviewers", [Action.Refresh]: "reload" })}   w window   b workspace`, inner))));
  rows.push(boxBottom(width, list.kind === "reviewers" ? `${list.rows.length} reviewer${list.rows.length === 1 ? "" : "s"}, ${dropCandidates(list.rows).length} to drop` : `${list.rows.length} panel${list.rows.length === 1 ? "" : "s"}`));

  return rows;
}

/** Three rows under the list. */
function detailLines(list: ReviewRows, selected: number, inner: number): string[] {
  if (list.kind === "reviewers") {
    const r = list.rows[selected];
    const verdict = r?.verdict === "never-finds" ? colorize(`found nothing in ${r.runs} runs: a candidate for review.exclude`, "red") : r?.verdict === "only-duplicates" ? colorize(`only duplicates in ${r.runs} runs: a candidate for review.exclude`, "red") : "";

    return [fit(r ? `found    ${r.found.changeRequested} change-requested, ${r.found.nit} nit, ${r.found.future} future; ${r.kept} kept, ${r.useful} useful; hit rate ${pct(r.hitRate)}` : "", inner), fit(r ? `time     ${duration(r.totalMs)} total, median ${duration(r.medianMs ?? 0)}, p95 ${duration(r.p95Ms ?? 0)}` : "", inner), fit(verdict, inner)];
  }

  const rec = list.rows[selected]?.record;
  const findings = rec?.reviewers.flatMap((t) => (t.findings ?? []).filter((f) => f.outcome !== "duplicate").map((f) => `${t.name}: ${f.severity} ${f.file}:${f.line} ${f.summary} [${f.outcome}]`)) ?? [];
  const skipped = rec?.skippedWhy?.map((s) => `${s.name} (${s.reason})`).join(", ");

  return [fit(rec ? `panel    ${rec.panel ?? "?"}${rec.codeReview === false ? "" : " + code-review"}; skipped: ${skipped || "none"}` : "", inner), fit(findings[0] ?? "", inner), fit(findings[1] ?? (findings.length > 2 ? "" : ""), inner)];
}
