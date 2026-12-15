import { reportError } from "./engine-error";
import { Action, Keyset, legendOf, moveSelection, resolve } from "./keys";
import { createPanePainter, guardPane } from "./pane-paint";
import { onResize } from "./frame-budget";
import type { RepoSummary, Summary } from "./history";
import type { DenialRow } from "./denial";
import type { HumanInput } from "./human-input";
import { HUMAN_CHROME, HUMAN_COLUMNS, HUMAN_DEFAULT, HUMAN_PRESETS, listHuman, readHumanRows, renderHuman } from "./perf-human";
import { metaDir } from "./paths";
import type { HookRow } from "./hook-stats";
import { listTimeouts, renderTimeouts, TIMEOUT_COLUMNS, TIMEOUT_DEFAULT, TIMEOUT_PRESETS, type TimeoutRow, timeoutView } from "./perf-timeouts";
import { HOOK_COLUMNS, HOOK_DEFAULT, HOOK_PRESETS, HOOKS_CHROME, hookView, type HookView, listHooks, renderHooks } from "./perf-hooks";
import type { ErrorRow } from "./engine-error-stats";
import { markErrorsSeen } from "./error-hint";
import { ERROR_COLUMNS, ERROR_DEFAULT, ERROR_PRESETS, listErrors, renderErrors } from "./perf-errors";
import { stageLabel, type StageTally } from "./stage-stats";
import { activeMs, type CommandRow, checkTotals, duration, emptySummary, pct, rankedRepos, formatTokens, topGroups, WINDOWS, type WorkspaceSummary } from "./history-report";
import { emptyPressure } from "./check-pressure";
import { cacheHitRate } from "./usage";
import { costLabel } from "./prices";
import { computePerf, loadPerf, type PerfViews, readPerfCache } from "./perf-cache";
import { serverRefreshPerf } from "./server-client";
import { PERF_TAB } from "./sidebar";
import { subscribeEvents } from "./events-client";
import { FINDING_COLUMNS, FINDING_DEFAULT, FINDING_PRESETS, FINDINGS_MODES, type FindingsMode, findingRows, findingsView, type FindingsView, listFindings, renderFindings } from "./perf-findings";
import type { StatsRow } from "./findings";
import { filterChoices, filterOf, nextFilter, stateOf, renderMobReview, REVIEW_DEFAULTS, REVIEW_PRESETS, REVIEWER_COLUMNS, reviewerList, RUN_COLUMNS, runList } from "./perf-review";
import type { ReviewerMetrics, WsReview } from "./review-metrics";
import { COMMAND_COLUMNS, COMMAND_DEFAULT, COMMAND_PRESETS, COMMAND_SOURCES, type CommandSource, DENIAL_COLUMNS, DENIAL_DEFAULT, DENIAL_PRESETS, dashboardMaxOffset, dashboardView, listCommands, listDenials, nextOf, nextView, renderCommands, renderDashboard, renderDenials, SESSIONS_CHROME, type View, VIEW_CHROME } from "./perf-views";
import { readView, shouldPoll } from "./mux-view";
import { listUsage, renderMachine, renderUsage, USAGE_COLUMNS, USAGE_DEFAULT, USAGE_PRESETS } from "./perf-usage";
import type { UsageRow } from "./usage-stats";
import { PROC_COLUMNS, PROC_DEFAULT, PROC_PRESETS, procRows, type ProcRow, renderProcs } from "./perf-procs";
import { DASH_DEFAULTS, REPO_DEFAULT, WORKSPACE_DEFAULT } from "./stats-defaults";
import { type Column, ColumnKind, cyclePreset, flipDirection, keepSelected, markCell, type SortState, sortRows, sortTitle, stepColumn } from "./table-sort";
import type { UsageSnapshot } from "./proc-usage";
import { sampleUsage } from "./usage-sample";
import { freshUsage, readUsage } from "./usage-file";
import { bold, boxBottom, boxRow, boxTop, colorize, decodeInput, dim, ENTER_SCREEN, fit, frame, inverse, LEAVE_SCREEN } from "./term";
import { CHECKS_POLL_MS, createChecksController } from "./checks-run";
import { ChecksMode } from "./checks";
import { COMMAND_KINDS, criteriaOf, filterCommands, filterNote, initialFilter, nextKind, nextThreshold } from "./call-filter";

export { rankedRepos, WINDOWS };

/** How long the hooks view keeps what it read from the hook timing files. */
const HOOKS_MAX_AGE_MS = 10_000;
const HUMAN_MAX_AGE_MS = 10_000;

/** What a row is: one workspace, or one repo (its check runs from every workspace). */
export type Grouping = "workspace" | "repo";

export const PERF_REFRESH_MS = 5_000;

/** How often the process view samples while it is on screen: htop's pace, not the server's. */
export const PROCS_REFRESH_MS = 2_000;

/** Workspaces with the most time first; those with no recorded time go last. */
export function ranked(list: readonly WorkspaceSummary[]): WorkspaceSummary[] {
  const total = ({ summary: s }: WorkspaceSummary) => s.turnMs + s.idleMs + checkTotals(s).ms;

  return [...list].sort((a, b) => total(b) - total(a) || a.ws.localeCompare(b.ws));
}

/** The workspace rows' columns: what the header cells are and how each sorts. */
export const WORKSPACE_COLUMNS: readonly Column<WorkspaceSummary>[] = [
  { id: "workspace", label: "workspace", kind: ColumnKind.String, value: (w) => w.ws },
  { id: "turns", label: "turns", kind: ColumnKind.Count, value: (w) => w.summary.turns },
  { id: "in turns", label: "in turns", kind: ColumnKind.Duration, value: (w) => w.summary.turnMs },
  { id: "model", label: "model", kind: ColumnKind.Duration, value: (w) => w.summary.modelMs },
  { id: "tools", label: "tools", kind: ColumnKind.Duration, value: (w) => w.summary.toolMs },
  { id: "block", label: "block", kind: ColumnKind.Duration, value: (w) => w.summary.blockedMs },
  { id: "idle", label: "idle", kind: ColumnKind.Duration, value: (w) => w.summary.idleMs },
  { id: "checks", label: "checks", kind: ColumnKind.Count, value: (w) => checkTotals(w.summary).count },
  { id: "check time", label: "check time", kind: ColumnKind.Duration, value: (w) => checkTotals(w.summary).ms },
];

/** The repo rows' columns. */
export const REPO_COLUMNS: readonly Column<RepoSummary>[] = [
  { id: "repo", label: "repo", kind: ColumnKind.String, value: (r) => r.repo },
  { id: "runs", label: "runs", kind: ColumnKind.Count, value: (r) => r.count },
  { id: "run time", label: "run time", kind: ColumnKind.Duration, value: (r) => r.ms },
  { id: "queued", label: "queued", kind: ColumnKind.Duration, value: (r) => r.queuedMs },
  { id: "failed", label: "failed", kind: ColumnKind.Count, value: (r) => r.failed },
];

/** Where the selected workspace's waiting went: blocked on the user (and why), idle, away, and its calls per turn. */
export function waitsLine(s: Summary): string {
  const blocked = `blocked ${duration(s.blockedMs)} (permission ${duration(s.permissionMs)} ${s.permissions}×, questions ${duration(s.questionMs)} ${s.questions}×)`;
  const away = s.awayMs > 0 ? `  away ${duration(s.awayMs)} (over 30m, not idle)` : "";

  return `waits   ${blocked}  idle ${duration(s.idleMs)}${away}  ${s.turns ? (s.toolCalls / s.turns).toFixed(1) : "0"} calls/turn`;
}

/** The selected workspace's tokens: input, output, cache, hit rate and context. */
export function tokensLine(s: Summary): string {
  const t = s.tokens;
  const hit = cacheHitRate(t);

  return `tokens  in ${formatTokens(t.input)} out ${formatTokens(t.output)} cache w ${formatTokens(t.cacheCreate)} r ${formatTokens(t.cacheRead)}  hit ${hit === undefined ? "n/a" : `${(hit * 100).toFixed(1)}%`}  context ${formatTokens(t.turns ? t.contextSum / t.turns : 0)} mean, ${formatTokens(t.peakContext)} peak`;
}

/** The selected workspace's cost, compactions and subagents on one line. */
export function extraLine(s: Summary): string {
  const parts: string[] = [];

  if (s.cost.priced + s.cost.unpriced > 0) parts.push(`cost ${costLabel(s.cost)}`);

  if (s.compaction.count) parts.push(`${s.compaction.count} compaction${s.compaction.count === 1 ? "" : "s"} (${s.compaction.auto} auto)`);

  if (s.subagents.count) parts.push(`${s.subagents.count} subagent run${s.subagents.count === 1 ? "" : "s"} ${duration(s.subagents.ms)}, cost ${costLabel(s.subagents.cost)}`);

  return parts.length ? `more    ${parts.join("   ")}` : "";
}

/** `34.2%` cells for the Claude split, so the columns line up. */
const split = (part: number, whole: number) => pct(part, whole).padStart(6);

/** The selected workspace's stages in one row, longest first: `stages CI fixes 2h10m ×2 · implement 1h05m`. */
export function stagesSummaryLine(stages: readonly StageTally[]): string {
  const parts = stages
    .filter((s) => s.wallMs > 0)
    .toSorted((a, b) => b.wallMs - a.wallMs)
    .map((s) => `${stageLabel(s.stage)} ${duration(s.wallMs)}${s.entries > 1 ? ` ×${s.entries}` : ""}`);

  return parts.length ? `stages  ${parts.join(" · ")}` : "";
}

/**
 * The tab as screen rows: a table with one row per workspace (Claude time split into model, tools, time blocked on the user
 * and idle; check runs), the selected workspace's slowest tools and checks, and a legend. Pure.
 */

export function renderPerf(list: readonly WorkspaceSummary[], selected: number, offset: number, height: number, width: number, windowLabel: string, message = "", sort?: SortState): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - SESSIONS_CHROME);
  const m = (label: string, width: number, id: string, left = false) => markCell(left ? label.padEnd(width) : label.padStart(width), label, sort, id);
  const header = `${m("workspace", 22, "workspace", true)} ${m("turns", 5, "turns")} ${m("in turns", 8, "in turns")}  ${m("model", 6, "model")} ${m("tools", 6, "tools")} ${m("block", 6, "block")} ${m("idle", 6, "idle")}  ${m("checks", 6, "checks")} ${m("check time", 10, "check time")}`;
  const rows: string[] = [boxTop(`Stats · ${windowLabel}${sort ? ` · ${sortTitle(sort, WORKSPACE_COLUMNS)}` : ""}`, width), boxRow(dim(fit(header, inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, { ws, summary: s }] of visible.entries()) {
    const active = activeMs(s);
    const checks = checkTotals(s);
    const line = `${ws.slice(0, 22).padEnd(22)} ${String(s.turns).padStart(5)} ${duration(s.turnMs).padStart(8)}  ${split(s.modelMs, active)} ${split(s.toolMs, active)} ${split(s.blockedMs, active)} ${split(s.idleMs, active)}  ${String(checks.count).padStart(6)} ${duration(checks.ms).padStart(10)}`;
    const text = fit(line, inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit("no history yet: it fills as Claude and checks run", inner)) : fit("", inner)));
  const chosen = list[selected]?.summary;
  const tools = chosen ? Object.entries(chosen.tools).sort(([, a], [, b]) => b.ms - a.ms).slice(0, 4) : [];
  const checkMs = chosen ? checkTotals(chosen).ms : 0;
  const byGroup = chosen ? topGroups(chosen.groups) : [];
  rows.push(boxRow(fit(tools.length ? `tools   ${tools.map(([t, v]) => `${t} ${v.count}× ${duration(v.ms)}`).join("   ")}` : "", inner)));
  rows.push(boxRow(fit(byGroup.length ? `checks  ${byGroup.map(([c, v]) => `${c} ${v.count}× ${duration(v.ms)} ${pct(v.ms, checkMs)}${v.failed ? colorize(` (${v.failed} failed)`, "red") : ""}`).join("   ")}` : "", inner)));
  rows.push(boxRow(fit(chosen ? waitsLine(chosen) : "", inner)));
  rows.push(boxRow(fit(chosen?.tokens.calls ? tokensLine(chosen) : "", inner)));
  rows.push(boxRow(fit(chosen ? extraLine(chosen) : "", inner)));
  rows.push(boxRow(fit(stagesSummaryLine(list[selected]?.stages ?? []), inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfSessions, { [Action.Refresh]: "reload" })}   w window   b by repo`, inner))));
  rows.push(boxBottom(width, `${list.length} workspace${list.length === 1 ? "" : "s"}`));

  return rows;
}

/**
 * The repo view as screen rows: one row per repo with its check runs (count, run time, queue wait, failures), and for
 * the selected repo each group's exact share of its check time, then the full command of each of its slowest groups. Pure.
 */
export function renderRepos(list: readonly RepoSummary[], selected: number, offset: number, height: number, width: number, windowLabel: string, message = "", sort?: SortState): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - VIEW_CHROME);
  const m = (label: string, width: number, id: string, left = false) => markCell(left ? label.padEnd(width) : label.padStart(width), label, sort, id);
  const header = `${m("repo", 22, "repo", true)} ${m("runs", 5, "runs")} ${m("run time", 9, "run time")} ${m("queued", 9, "queued")} ${m("failed", 6, "failed")}  slowest group`;
  const rows: string[] = [boxTop(`Stats by repo · ${windowLabel}${sort ? ` · ${sortTitle(sort, REPO_COLUMNS)}` : ""}`, width), boxRow(dim(fit(header, inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, r] of visible.entries()) {
    const [name, g] = topGroups(r.groups)[0] ?? ["", undefined];
    const line = `${r.repo.slice(0, 22).padEnd(22)} ${String(r.count).padStart(5)} ${duration(r.ms).padStart(9)} ${duration(r.queuedMs).padStart(9)} ${String(r.failed).padStart(6)}  ${name} ${g ? pct(g.ms, r.ms) : ""}`;
    const text = fit(line, inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit("no check runs yet: they fill as `overbridge check` runs", inner)) : fit("", inner)));
  const chosen = list[selected];
  const groups = chosen ? topGroups(chosen.groups) : [];
  const total = chosen?.ms ?? 0;
  rows.push(boxRow(fit(groups.length ? `groups  ${groups.slice(0, 5).map(([n, g]) => `${n} ${g.count}× ${duration(g.ms)} ${pct(g.ms, total)}${g.failed ? colorize(` (${g.failed} failed)`, "red") : ""}`).join("   ")}` : "", inner)));
  rows.push(boxRow(fit(groups.length ? `command ${groups.slice(0, 3).map(([n, g]) => `${n}: ${g.fulls[0] ?? n}`).join("   ")}` : "", inner)));
  rows.push(boxRow(fit(groups.length ? `queued  ${groups.slice(0, 5).map(([n, g]) => `${n} ${duration(g.queuedMs)}`).join("   ")}` : "", inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfSessions, { [Action.Refresh]: "reload" })}   w window   b by workspace`, inner))));
  rows.push(boxBottom(width, `${list.length} repo${list.length === 1 ? "" : "s"}`));

  return rows;
}

/** The rows on screen, tagged with what they are, so the renderer needs no cast. */
export type PerfList =
  | { kind: "repo"; rows: readonly RepoSummary[] }
  | { kind: "workspace"; rows: readonly WorkspaceSummary[] }
  | { kind: "commands"; rows: readonly CommandRow[] }
  | { kind: "denials"; rows: readonly DenialRow[] }
  | { kind: "human"; rows: readonly HumanInput[] }
  | { kind: "hooks"; rows: readonly HookRow[] }
  | { kind: "timeouts"; rows: readonly TimeoutRow[] }
  | { kind: "errors"; rows: readonly ErrorRow[] }
  | { kind: "findings"; rows: readonly StatsRow[] }
  | { kind: "reviewers"; rows: readonly ReviewerMetrics[] }
  | { kind: "review runs"; rows: readonly WsReview[] }
  | { kind: "procs"; rows: readonly ProcRow[] }
  | { kind: "usage"; rows: readonly UsageRow[] }
  | { kind: "machine"; rows: readonly never[] }
  | { kind: "dashboard"; rows: readonly never[] }
  | { kind: "checks"; rows: readonly never[] };

const CHECKS_MODES: Partial<Record<View, ChecksMode>> = {
  checks: ChecksMode.Queue,
  "check runs": ChecksMode.Recent,
  "bash calls": ChecksMode.BashCalls,
  "repl calls": ChecksMode.ReplCalls,
  "tool calls": ChecksMode.ToolCalls,
};

/** The columns of a list view, for the sort keys. */
/** The actions the dashboard's tables take: focus moves and the sort keys. */
const DASH_KEYS: ReadonlySet<Action> = new Set([Action.NextTable, Action.PrevTable, Action.SortNext, Action.SortPrev, Action.SortDir]);

/** The list views that have columns to sort by. */
type Sortable = Exclude<PerfList["kind"], "dashboard" | "checks" | "machine">;

const sortColumns = (kind: Sortable): readonly Column<never>[] => ({ usage: USAGE_COLUMNS, workspace: WORKSPACE_COLUMNS, repo: REPO_COLUMNS, commands: COMMAND_COLUMNS, denials: DENIAL_COLUMNS, human: HUMAN_COLUMNS, errors: ERROR_COLUMNS, hooks: HOOK_COLUMNS, timeouts: TIMEOUT_COLUMNS, findings: FINDING_COLUMNS, reviewers: REVIEWER_COLUMNS, "review runs": RUN_COLUMNS, procs: PROC_COLUMNS })[kind];

/** The columns `s` steps through in a list view; none for a view that has no presets. */
function sortPresets(kind: Sortable, mode: "reviewers" | "runs"): readonly string[] | undefined {
  switch (kind) {
    case "commands":
      return COMMAND_PRESETS;
    case "denials":
      return DENIAL_PRESETS;
    case "human":
      return HUMAN_PRESETS;
    case "hooks":
      return HOOK_PRESETS;
    case "timeouts":
      return TIMEOUT_PRESETS;
    case "findings":
      return FINDING_PRESETS;
    case "errors":
      return ERROR_PRESETS;
    case "procs":
      return PROC_PRESETS;
    case "usage":
      return USAGE_PRESETS;
    case "reviewers":
    case "review runs":
      return REVIEW_PRESETS[mode];
    default:
      return undefined;
  }
}

/** What names each row of a list, so the cursor stays on its row when the list is re-sorted or re-read. */
function rowKeys(list: PerfList): string[] {
  switch (list.kind) {
    case "workspace":
      return list.rows.map((r) => r.ws);
    case "repo":
      return list.rows.map((r) => r.repo);
    case "commands":
      return list.rows.map((r) => `${r.source}:${r.label}`);
    case "denials":
      return list.rows.map((r) => `${r.source}:${r.rule}`);
    case "human":
      return list.rows.map((r) => `${r.ws}@${r.at}:${r.chars}`);
    case "hooks":
      return list.rows.map((r) => `${r.hook}:${r.event}:${r.impl}`);
    case "timeouts":
      return list.rows.map((r) => `${r.repo}:${r.command}`);
    case "errors":
      return list.rows.map((r) => r.fp);
    case "findings":
      return list.rows.map((r) => r.key);
    case "reviewers":
      return list.rows.map((r) => r.name);
    case "review runs":
      return list.rows.map((r) => `${r.ws}@${r.record.at}`);
    case "procs":
      return list.rows.map((r) => r.key);
    case "usage":
      return list.rows.map((r) => r.ws);
    default:
      return [];
  }
}

/** The check queue's mode for a perf view, or undefined for a view of the history. */
export const checksModeOf = (view: View): ChecksMode | undefined => CHECKS_MODES[view];

/** `overbridge perf`: the @perf tab's pane (shown as Stats). */
export async function perfPane() {
  guardPane("perf");

  let windowAt = 1;
  /** Until `w` is pressed in a check or call view, each of them keeps its own window (an hour for calls, a day for check runs). */
  let windowPicked = false;
  let selected = 0;
  let offset = 0;
  let scroll = 0;
  let grouping: Grouping = "workspace";
  let view: View = "dashboard";
  let source: CommandSource = "all";
  let commandFilter = initialFilter();

  /** The sort of each list view while the pane lives, by `sortKey`; a view with none shows its default order. */
  const sorts = new Map<string, SortState | undefined>([
    ["commands", COMMAND_DEFAULT],
    ["denials", DENIAL_DEFAULT],
    ["human", HUMAN_DEFAULT],
    ["errors", ERROR_DEFAULT],
    ["usage", USAGE_DEFAULT],
    ["hooks", HOOK_DEFAULT],
    ["timeouts", TIMEOUT_DEFAULT],
    ["findings", FINDING_DEFAULT],
    ["procs", PROC_DEFAULT],
    ["workspace", WORKSPACE_DEFAULT],
    ["repo", REPO_DEFAULT],
    ["mob:reviewers", REVIEW_DEFAULTS.reviewers],
    ["mob:runs", REVIEW_DEFAULTS.runs],
  ]);

  /** The dashboard's sortable tables: the sort of each by `DashTable.id`, and the one the sort keys act on. */
  const dashSorts = new Map<string, SortState>(DASH_DEFAULTS);
  let dashFocus: string | undefined;
  let reviewMode: "reviewers" | "runs" = "reviewers";
  let reviewRepo: string | undefined;
  let reviewWs: string | undefined;
  let views: PerfViews = loadPerf();
  let usage: UsageSnapshot | undefined = freshUsage(readUsage());
  let tree = false;
  let expanded = new Set<string>();
  const checks = createChecksController();

  const window = () => views.windows[WINDOWS[windowAt]!.label] ?? { workspaces: [], repos: [], dashboard: emptySummary(), commands: [], prs: [], cycles: [], pressure: emptyPressure(), stages: [], reclaims: [], denials: [], errors: [], reviews: [], usage: [] };

  /** The hooks view reads the hook timing files, not perf.json: kept this long so a redraw does not reread them. */
  let hookCache: { label: string; at: number; view: HookView } | undefined;

  const hooks = (): HookView => {
    const w = WINDOWS[windowAt]!;

    if (!hookCache || hookCache.label !== w.label || Date.now() - hookCache.at > HOOKS_MAX_AGE_MS) hookCache = { label: w.label, at: Date.now(), view: hookView(w.ms === undefined ? 0 : Date.now() - w.ms) };

    return hookCache.view;
  };

  /** The human view reads the local prompt store, not perf.json: kept briefly so a redraw does not reread it. */
  let humanCache: { label: string; at: number; rows: HumanInput[] } | undefined;
  let humanQuery = "";
  let searching = false;

  const humanRows = (): HumanInput[] => {
    const w = WINDOWS[windowAt]!;

    if (!humanCache || humanCache.label !== w.label || Date.now() - humanCache.at > HUMAN_MAX_AGE_MS) humanCache = { label: w.label, at: Date.now(), rows: readHumanRows(metaDir(), w.ms) };

    return humanCache.rows;
  };

  let timeoutCache: { label: string; at: number; rows: TimeoutRow[] } | undefined;

  const timeouts = (): TimeoutRow[] => {
    const w = WINDOWS[windowAt]!;

    if (!timeoutCache || timeoutCache.label !== w.label || Date.now() - timeoutCache.at > HOOKS_MAX_AGE_MS) timeoutCache = { label: w.label, at: Date.now(), rows: timeoutView(w.ms === undefined ? 0 : Date.now() - w.ms) };

    return timeoutCache.rows;
  };

  let findingsMode: FindingsMode = "source";
  let findingsCache: { label: string; at: number; view: FindingsView } | undefined;

  const findings = (): FindingsView => {
    const w = WINDOWS[windowAt]!;

    if (!findingsCache || findingsCache.label !== w.label || Date.now() - findingsCache.at > HOOKS_MAX_AGE_MS) findingsCache = { label: w.label, at: Date.now(), view: findingsView(w.ms === undefined ? 0 : Date.now() - w.ms) };

    return findingsCache.view;
  };

  const reviewFilter = () => filterOf(reviewRepo, reviewWs);

  const rows = (): PerfList => {
    if (view === "dashboard") return { kind: "dashboard", rows: [] };

    if (checksModeOf(view) !== undefined) return { kind: "checks", rows: [] };

    if (view === "procs") return { kind: "procs", rows: procRows(usage, { tree, expanded, sort: sorts.get("procs") }) };

    if (view === "usage") return { kind: "usage", rows: listUsage(window().usage ?? [], sorts.get("usage")) };

    if (view === "machine") return { kind: "machine", rows: [] };

    if (view === "denials") return { kind: "denials", rows: listDenials(window().denials, sorts.get("denials")) };

    if (view === "human") return { kind: "human", rows: listHuman(humanRows(), humanQuery, sorts.get("human")) };

    if (view === "hooks") return { kind: "hooks", rows: listHooks(hooks().rows, sorts.get("hooks")) };

    if (view === "timeouts") return { kind: "timeouts", rows: listTimeouts(timeouts(), sorts.get("timeouts")) };

    if (view === "findings") return { kind: "findings", rows: listFindings(findingRows(findings(), findingsMode), sorts.get("findings")) };

    if (view === "errors") return { kind: "errors", rows: listErrors(window().errors, sorts.get("errors")) };

    if (view === "mob review") return reviewMode === "runs" ? { kind: "review runs", rows: runList(window().reviews, reviewFilter(), sorts.get("mob:runs")) } : { kind: "reviewers", rows: reviewerList(window().reviews, reviewFilter(), sorts.get("mob:reviewers")) };

    if (view === "commands") return { kind: "commands", rows: filterCommands(listCommands(window().commands, source, sorts.get("commands")), criteriaOf(commandFilter)) };

    return grouping === "repo" ? { kind: grouping, rows: sortRows(rankedRepos(window().repos), REPO_COLUMNS, sorts.get("repo")) } : { kind: grouping, rows: sortRows(ranked(window().workspaces), WORKSPACE_COLUMNS, sorts.get("workspace")) };
  };

  let list = rows();

  let reloadedAtMs = Date.now();
  let reloading = false;
  let forceNext = false;
  let notice = "";
  const painter = createPanePainter();

  /** The dashboard as lines, with its tables sorted and the focused one marked. */
  const dashboard = () => {
    const w = window();

    return dashboardView(w.dashboard, w.workspaces.length, w.commands, { prs: w.prs, cycles: w.cycles, pressure: w.pressure, idle: views.idle, idleDays: views.idleDays, stages: w.stages, reclaims: w.reclaims, denials: w.denials, sorts: dashSorts, focus: dashFocus });
  };

  /** Focus the next or previous table, or move the focused table's sort; the dashboard scrolls to the focused table. */
  const dashKey = (action: Action) => {
    const tables = dashboard().tables;
    const at = tables.findIndex((t) => t.id === dashFocus);

    if (action === Action.NextTable || action === Action.PrevTable) {
      const next = tables[at < 0 ? (action === Action.NextTable ? 0 : tables.length - 1) : (at + (action === Action.NextTable ? 1 : -1) + tables.length) % tables.length];

      if (next) {
        dashFocus = next.id;
        scroll = next.line;
      }

      return;
    }

    const table = tables[at];

    if (!table) {
      notice = "tab picks a table to sort";

      return;
    }

    const current = dashSorts.get(table.id);
    const next = action === Action.SortNext ? stepColumn(current, table.columns, 1) : action === Action.SortPrev ? stepColumn(current, table.columns, -1) : flipDirection(current, table.columns);

    if (next) dashSorts.set(table.id, next);
    scroll = table.line;
  };

  /** Rebuild the list and keep the cursor on the same row (a workspace, command, group, process...), or the nearest one left. */
  const keepSelection = () => {
    const key = rowKeys(list)[selected];
    list = rows();
    selected = keepSelected(rowKeys(list), key, (k) => k, selected);
  };

  /** The key of the sort in force for the list on screen, or undefined for a list that has none. */
  const sortKey = (): string | undefined => (list.kind === "reviewers" ? "mob:reviewers" : list.kind === "review runs" ? "mob:runs" : list.kind === "dashboard" || list.kind === "checks" || list.kind === "machine" ? undefined : list.kind);

  /** Move the sort of the list on screen by a sort key, keeping the cursor on its row. */
  const resort = (action: Action) => {
    const key = sortKey();

    if (key === undefined || list.kind === "dashboard" || list.kind === "checks" || list.kind === "machine") return;
    const columns = sortColumns(list.kind);
    const presets = sortPresets(list.kind, reviewMode);
    const current = sorts.get(key);

    if (action === Action.SortNext) sorts.set(key, stepColumn(current, columns, 1));
    else if (action === Action.SortPrev) sorts.set(key, stepColumn(current, columns, -1));
    else if (action === Action.SortDir) sorts.set(key, flipDirection(current, columns));
    else if (presets) sorts.set(key, cyclePreset(current, columns, presets));

    keepSelection();
  };

  /** Back to the top of a rebuilt list. */
  let seenFor: unknown;

  const reset = () => {
    selected = offset = scroll = 0;
    list = rows();
  };

  const draw = () => {
    const height = process.stdout.rows ?? 24;
    const width = process.stdout.columns ?? 80;
    selected = Math.min(selected, Math.max(0, list.rows.length - 1));
    const label = WINDOWS[windowAt]!.label;

    if (list.kind === "checks") {
      painter.paint(frame(checks.lines(height, width), height, width));

      return;
    }

    if (list.kind === "dashboard") {
      const lines = dashboard().lines;
      scroll = Math.max(0, Math.min(scroll, dashboardMaxOffset(lines.length, height)));
      painter.paint(frame(renderDashboard(lines, scroll, height, width, label, notice), height, width));

      return;
    }

    if (list.kind === "machine") {
      painter.paint(frame(renderMachine(window().machine, height, width, label, notice, Date.now(), window().limits), height, width));

      return;
    }

    const body = Math.max(1, height - (list.kind === "workspace" ? SESSIONS_CHROME : list.kind === "human" ? HUMAN_CHROME : list.kind === "hooks" ? HOOKS_CHROME : VIEW_CHROME));

    if (selected < offset) offset = selected;

    if (selected >= offset + body) offset = selected - body + 1;

    if (list.kind === "procs") {
      painter.paint(frame(renderProcs(list.rows, selected, offset, height, width, { snapshot: usage, sort: sorts.get("procs"), tree, message: notice, now: Date.now() }), height, width));

      return;
    }

    if (list.kind === "reviewers" || list.kind === "review runs") {
      painter.paint(frame(renderMobReview(list, selected, offset, height, width, label, stateOf(reviewMode, sorts.get(reviewMode === "runs" ? "mob:runs" : "mob:reviewers"), reviewRepo, reviewWs), notice), height, width));

      return;
    }

    if (list.kind === "usage") {
      painter.paint(frame(renderUsage(list.rows, selected, offset, height, width, label, WINDOWS[windowAt]!.ms, sorts.get("usage"), notice, Date.now(), window().limits), height, width));

      return;
    }


    if (list.kind === "hooks") {
      painter.paint(frame(renderHooks(hooks(), list.rows, selected, offset, height, width, label, sorts.get("hooks"), HOOKS_CHROME, notice), height, width));

      return;
    }

    if (list.kind === "timeouts") {
      painter.paint(frame(renderTimeouts(list.rows, selected, offset, height, width, label, sorts.get("timeouts"), VIEW_CHROME, notice), height, width));

      return;
    }

    if (list.kind === "findings") {
      painter.paint(frame(renderFindings(findings(), findingsMode, list.rows, selected, offset, height, width, label, sorts.get("findings"), VIEW_CHROME, notice), height, width));

      return;
    }

    if (list.kind === "errors") {
      // once per row set, not per paint: a redraw would rewrite the seen file and wake every sidebar
      if (seenFor !== list) {
        markErrorsSeen();
        seenFor = list;
      }

      painter.paint(frame(renderErrors(list.rows, selected, offset, height, width, label, sorts.get("errors"), notice), height, width));

      return;
    }

    if (list.kind === "human") {
      painter.paint(frame(renderHuman(list.rows, selected, offset, height, width, label, sorts.get("human"), humanQuery, searching, window().dashboard.human, notice), height, width));

      return;
    }

    if (list.kind === "denials") {
      painter.paint(frame(renderDenials(list.rows, selected, offset, height, width, label, sorts.get("denials"), notice), height, width));

      return;
    }

    const screen = list.kind === "commands" ? renderCommands(list.rows, selected, offset, height, width, label, source, sorts.get("commands"), notice, { note: filterNote(commandFilter), total: listCommands(window().commands, source, sorts.get("commands")).length }) : list.kind === "repo" ? renderRepos(list.rows, selected, offset, height, width, label, notice, sorts.get("repo")) : renderPerf(list.rows, selected, offset, height, width, label, notice, sorts.get("workspace"));
    painter.paint(frame(screen, height, width));
  };

  /** Ask the server for fresh views (`force`: a rebuild that starts now, for the user's `r`), else compute them here. */
  const reload = async (force: boolean): Promise<void> => {
    if (reloading) {
      // a forced rebuild asked for during another reload runs when that one ends
      forceNext ||= force;

      return;
    }

    reloading = true;
    reloadedAtMs = Date.now();

    try {
      const built = await serverRefreshPerf(force ? { force } : {});
      views = (built ? readPerfCache() : undefined) ?? computePerf();
      keepSelection();
      notice = "";
    } catch (e) {
      // keep the last views on screen
      reportError("panes", e, { what: "stats reload" });
      notice = `reload failed: ${e instanceof Error ? e.message : String(e)}`;
    } finally {
      reloading = false;
    }

    draw();

    if (forceNext) {
      forceNext = false;
      await reload(true);
    }
  };

  const quit = () => {
    process.stdout.write(LEAVE_SCREEN);
    process.stdin.setRawMode?.(false);
    process.exit(0);
  };

  process.stdout.write(ENTER_SCREEN);
  process.stdin.setRawMode?.(true);
  process.stdin.setEncoding("utf8");
  process.stdin.on("data", (data: string) => {
    for (const input of decodeInput(data)) {
      if (input.kind !== "key") continue;

      if (searching && view === "human") {
        // typing a search: every key is text until enter keeps it or escape clears it
        if (input.key === "enter") searching = false;
        else if (input.key === "escape" || input.key === "ctrl-c") {
          searching = false;
          humanQuery = "";
        } else if (input.key === "\x7f" || input.key === "\b") humanQuery = [...humanQuery].slice(0, -1).join("");
        else if ([...input.key].length === 1 && input.key >= " ") humanQuery += input.key;

        reset();
        continue;
      }

      const keyset = view === "dashboard" ? Keyset.perfDashboard : view === "commands" ? Keyset.perfCommands : view === "denials" ? Keyset.perfDenials : view === "human" ? Keyset.perfHuman : view === "errors" ? Keyset.perfErrors : view === "hooks" ? Keyset.perfHooks : view === "timeouts" ? Keyset.perfTimeouts : view === "findings" ? Keyset.perfFindings : view === "usage" ? Keyset.perfUsage : view === "machine" ? Keyset.perfMachine : view === "mob review" ? Keyset.perfReviews : view === "procs" ? Keyset.perfProcs : Keyset.perfSessions;
      const action = resolve(keyset, input.key);

      if (action === Action.Quit) quit();
      else if (action === Action.View) {
        view = nextView(view);
        const mode = checksModeOf(view);

        if (mode !== undefined) {
          if (windowPicked) checks.setWindow(WINDOWS[windowAt]!.label, WINDOWS[windowAt]!.ms);
          checks.show(mode);
        }

        reset();
      } else if (input.key === "w" && checksModeOf(view) !== undefined && checksModeOf(view) !== ChecksMode.Queue) {
        windowAt = (windowAt + 1) % WINDOWS.length;
        windowPicked = true;
        checks.setWindow(WINDOWS[windowAt]!.label, WINDOWS[windowAt]!.ms);
        list = rows();
      } else if (checksModeOf(view) !== undefined) checks.key(input.key);
      else if (view === "dashboard" && action !== undefined && DASH_KEYS.has(action)) dashKey(action);
      else if (view === "dashboard" && (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom)) {
        // Bottom overshoots on purpose: the draw clamps the scroll to the last line
        scroll = action === Action.Down ? scroll + 1 : action === Action.Up ? scroll - 1 : action === Action.Top ? 0 : Number.MAX_SAFE_INTEGER;
      } else if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) selected = moveSelection(action, selected, list.rows.length);
      else if (action === Action.Source && view === "commands") {
        source = nextOf(COMMAND_SOURCES, source);
        reset();
      } else if (view === "human" && action === Action.Filter) {
        searching = true;
      } else if (view === "commands" && (action === Action.Filter || input.key === "t")) {
        const next = action === Action.Filter ? nextKind(commandFilter, COMMAND_KINDS) : nextThreshold(commandFilter);

        notice = next === commandFilter ? "t sets the threshold of the slow filter" : "";
        commandFilter = next;
        reset();
      } else if ((action === Action.Sort || action === Action.SortNext || action === Action.SortPrev || action === Action.SortDir) && sortKey() !== undefined) {
        resort(action);
      } else if (view === "findings" && action === Action.Enter) {
        findingsMode = FINDINGS_MODES[(FINDINGS_MODES.indexOf(findingsMode) + 1) % FINDINGS_MODES.length]!;
        reset();
      } else if (view === "mob review" && (action === Action.Source || action === Action.Enter || input.key === "b")) {
        const choices = filterChoices(window().reviews);

        if (action === Action.Source) reviewRepo = nextFilter(choices.repos, reviewRepo);
        else if (action === Action.Enter) reviewMode = reviewMode === "reviewers" ? "runs" : "reviewers";
        else reviewWs = nextFilter(choices.workspaces, reviewWs);
        reset();
      } else if (action === Action.Expand && list.kind === "procs") {
        const group = list.rows[selected]?.group;

        if (group !== undefined) {
          expanded = new Set(expanded.has(group) ? [...expanded].filter((g) => g !== group) : [...expanded, group]);
          keepSelection();
        }
      } else if (input.key === "t" && view === "procs") {
        tree = !tree;
        expanded = new Set();
        keepSelection();
      } else if (input.key === "b" && view === "sessions") {
        grouping = grouping === "repo" ? "workspace" : "repo";
        reset();
      } else if (input.key === "w") {
        // every window is in the views already
        windowAt = (windowAt + 1) % WINDOWS.length;
        list = rows();
      } else if (action === Action.Refresh && view === "procs") {
        usage = sampleUsage(usage) ?? usage;
        keepSelection();
      } else if (action === Action.Refresh) {
        hookCache = undefined;
        humanCache = undefined;
        void reload(true);
      }
    }

    draw();
  });
  onResize(process.stdout, draw, () => painter.invalidate());

  // a hidden tab reloads only now and then (shouldPoll), and an unchanged frame is not written
  // a `perf` event means the server wrote perf.json: read it at once (no new rebuild), and a hidden tab stops polling
  const showCached = () => {
    const cached = readPerfCache();

    if (!cached) return;
    views = cached;
    list = rows();
    draw();
  };

  const events = subscribeEvents({
    onChange: (key) => {
      if (key === "perf") showCached();
    },
    onConnection: (up) => {
      if (up) showCached();
    },
  });

  setInterval(() => {
    if (shouldPoll(PERF_TAB, readView(), reloadedAtMs, Date.now(), events.live())) void reload(false);
  }, PERF_REFRESH_MS);

  // the check queue moves by the second, so its views re-read it on their own tick
  setInterval(() => {
    if (checksModeOf(view) === undefined || readView().focused !== PERF_TAB) return;
    checks.tick();
    draw();
  }, CHECKS_POLL_MS);

  // the process view samples itself while it is on screen and focused, and reads the server's sample otherwise
  setInterval(() => {
    if (view !== "procs") return;
    usage = readView().focused === PERF_TAB ? (sampleUsage(usage) ?? usage) : (freshUsage(readUsage()) ?? usage);
    keepSelection();
    draw();
  }, PROCS_REFRESH_MS);
  draw();
  await new Promise(() => {});
}
