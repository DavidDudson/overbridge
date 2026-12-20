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
import { activeMs, type CommandRow, checkTotals, duration, emptySummary, pct, rankedRepos, formatTokens, topGroups, WINDOWS, type WindowView, type WorkspaceSummary } from "./history-report";
import { emptyPressure } from "./check-pressure";
import { cacheHitRate } from "./usage";
import { costLabel } from "./prices";
import { loadPerf, type PerfViews, readPerfCache } from "./perf-cache";
import { serverRefreshPerf } from "./server-client";
import { PERF_TAB } from "./sidebar";
import { subscribeEvents } from "./events-client";
import { FINDING_COLUMNS, FINDING_DEFAULT, FINDING_PRESETS, FINDINGS_MODES, type FindingsMode, findingRows, findingsView, type FindingsView, listFindings, renderFindings } from "./perf-findings";
import type { StatsRow } from "./findings";
import { filterChoices, filterOf, nextFilter, stateOf, renderMobReview, REVIEW_DEFAULTS, REVIEW_PRESETS, REVIEWER_COLUMNS, reviewerList, RUN_COLUMNS, runList } from "./perf-review";
import type { ReviewerMetrics, WsReview } from "./review-metrics";
import { COMMAND_COLUMNS, COMMAND_DEFAULT, COMMAND_PRESETS, COMMAND_SOURCES, type CommandSource, DENIAL_COLUMNS, DENIAL_DEFAULT, DENIAL_PRESETS, dashboardMaxOffset, type DashboardView, dashboardView, listCommands, listDenials, nextOf, nextView, renderCommands, renderDashboard, renderDenials, SESSIONS_CHROME, type View, VIEW_CHROME } from "./perf-views";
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

export { rankedRepos };

/** How long the hooks view keeps what it read from the hook timing files. */
const HOOKS_MAX_AGE_MS = 10_000;
const HUMAN_MAX_AGE_MS = 10_000;

/** What a row is: one workspace, or one repo (its check runs from every workspace). */
type Grouping = "workspace" | "repo";

const PERF_REFRESH_MS = 5_000;

/** How often the process view samples while it is on screen: htop's pace, not the server's. */
const PROCS_REFRESH_MS = 2_000;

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
function waitsLine(s: Summary): string {
  const blocked = `blocked ${duration(s.blockedMs)} (permission ${duration(s.permissionMs)} ${s.permissions}×, questions ${duration(s.questionMs)} ${s.questions}×)`;
  const away = s.awayMs > 0 ? `  away ${duration(s.awayMs)} (over 30m, not idle)` : "";

  return `waits   ${blocked}  idle ${duration(s.idleMs)}${away}  ${s.turns ? (s.toolCalls / s.turns).toFixed(1) : "0"} calls/turn`;
}

/** The selected workspace's tokens: input, output, cache, hit rate and context. */
function tokensLine(s: Summary): string {
  const t = s.tokens;
  const hit = cacheHitRate(t);

  return `tokens  in ${formatTokens(t.input)} out ${formatTokens(t.output)} cache w ${formatTokens(t.cacheCreate)} r ${formatTokens(t.cacheRead)}  hit ${hit === undefined ? "n/a" : `${(hit * 100).toFixed(1)}%`}  context ${formatTokens(t.turns ? t.contextSum / t.turns : 0)} mean, ${formatTokens(t.peakContext)} peak`;
}

/** The selected workspace's cost, compactions and subagents on one line. */
function extraLine(s: Summary): string {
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

/** Where a table sits on screen: its scroll offset, size and the window it shows. */
interface TableView {
  offset: number;
  height: number;
  width: number;
  windowLabel: string;
}

/** What `pageRows` needs besides the lines: the cursor, the scroll, the room, and what an empty list says. */
interface PageSpec {
  selected: number;
  offset: number;
  body: number;
  inner: number;
  total: number;
  empty: string;
}

/** A header cell maker: pads a label to its column and marks it when it is the sort column. */
const markedCell =
  (sort: SortState | undefined) =>
  (label: string, width: number, id: string, left = false) =>
    markCell(left ? label.padEnd(width) : label.padStart(width), label, sort, id);

/** One page of table rows: the cursor row inverted, then blank fill (the first fill row says `empty` when the list is). */
function pageRows(lines: readonly string[], page: PageSpec): string[] {
  const rows = lines.map((line, i) => {
    const text = fit(line, page.inner);

    return boxRow(page.offset + i === page.selected ? inverse(text) : text);
  });

  for (let i = lines.length; i < page.body; i++) rows.push(boxRow(page.total === 0 && i === 0 ? dim(fit(page.empty, page.inner)) : fit("", page.inner)));

  return rows;
}

/** The message row, or the key legend when there is no message. */
function footerRow(message: string, otherView: string, inner: number): string {
  return boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfSessions, { [Action.Refresh]: "reload" })}   w window   ${otherView}`, inner)));
}

/** A row of detail text, fitted to the box. */
const detailRow = (line: string, inner: number) => boxRow(fit(line, inner));

const workspaceLine = ({ ws, summary: s }: WorkspaceSummary): string => {
  const active = activeMs(s);
  const checks = checkTotals(s);

  return `${ws.slice(0, 22).padEnd(22)} ${String(s.turns).padStart(5)} ${duration(s.turnMs).padStart(8)}  ${split(s.modelMs, active)} ${split(s.toolMs, active)} ${split(s.blockedMs, active)} ${split(s.idleMs, active)}  ${String(checks.count).padStart(6)} ${duration(checks.ms).padStart(10)}`;
};

/** The selected workspace's slowest tools. */
function toolsLine(s: Summary | undefined): string {
  const tools = s ? Object.entries(s.tools).sort(([, a], [, b]) => b.ms - a.ms).slice(0, 4) : [];

  return tools.length ? `tools   ${tools.map(([t, v]) => `${t} ${v.count}× ${duration(v.ms)}`).join("   ")}` : "";
}

/** The selected workspace's check groups with their share of its check time. */
function checkGroupsLine(s: Summary | undefined): string {
  const byGroup = s ? topGroups(s.groups) : [];
  const checkMs = s ? checkTotals(s).ms : 0;

  return byGroup.length ? `checks  ${byGroup.map(([c, v]) => `${c} ${v.count}× ${duration(v.ms)} ${pct(v.ms, checkMs)}${v.failed ? colorize(` (${v.failed} failed)`, "red") : ""}`).join("   ")}` : "";
}

/** The six detail rows under the workspace table, for the selected workspace. */
function workspaceDetails(entry: WorkspaceSummary | undefined, inner: number): string[] {
  const chosen = entry?.summary;
  const lines = [toolsLine(chosen), checkGroupsLine(chosen), chosen ? waitsLine(chosen) : "", chosen?.tokens.calls ? tokensLine(chosen) : "", chosen ? extraLine(chosen) : "", stagesSummaryLine(entry?.stages ?? [])];

  return lines.map((line) => detailRow(line, inner));
}

/**
 * The tab as screen rows: a table with one row per workspace (Claude time split into model, tools, time blocked on the user
 * and idle; check runs), the selected workspace's slowest tools and checks, and a legend. Pure.
 */
export function renderPerf(list: readonly WorkspaceSummary[], selected: number, view: TableView, message = "", sort?: SortState): string[] {
  const inner = view.width - 4;
  const body = Math.max(1, view.height - SESSIONS_CHROME);
  const m = markedCell(sort);
  const header = `${m("workspace", 22, "workspace", true)} ${m("turns", 5, "turns")} ${m("in turns", 8, "in turns")}  ${m("model", 6, "model")} ${m("tools", 6, "tools")} ${m("block", 6, "block")} ${m("idle", 6, "idle")}  ${m("checks", 6, "checks")} ${m("check time", 10, "check time")}`;
  const page = { selected, offset: view.offset, body, inner, total: list.length, empty: "no history yet: it fills as Claude and checks run" };

  return [
    boxTop(`Stats · ${view.windowLabel}${sort ? ` · ${sortTitle(sort, WORKSPACE_COLUMNS)}` : ""}`, view.width),
    boxRow(dim(fit(header, inner))),
    ...pageRows(list.slice(view.offset, view.offset + body).map(workspaceLine), page),
    ...workspaceDetails(list[selected], inner),
    footerRow(message, "b by repo", inner),
    boxBottom(view.width, `${list.length} workspace${list.length === 1 ? "" : "s"}`),
  ];
}

const repoLine = (r: RepoSummary): string => {
  const [name, g] = topGroups(r.groups)[0] ?? ["", undefined];

  return `${r.repo.slice(0, 22).padEnd(22)} ${String(r.count).padStart(5)} ${duration(r.ms).padStart(9)} ${duration(r.queuedMs).padStart(9)} ${String(r.failed).padStart(6)}  ${name} ${g ? pct(g.ms, r.ms) : ""}`;
};

/** The three detail rows under the repo table, for the selected repo. */
function repoDetails(chosen: RepoSummary | undefined, inner: number): string[] {
  const groups = chosen ? topGroups(chosen.groups) : [];
  const total = chosen?.ms ?? 0;

  const lines = groups.length
    ? [
        `groups  ${groups.slice(0, 5).map(([n, g]) => `${n} ${g.count}× ${duration(g.ms)} ${pct(g.ms, total)}${g.failed ? colorize(` (${g.failed} failed)`, "red") : ""}`).join("   ")}`,
        `command ${groups.slice(0, 3).map(([n, g]) => `${n}: ${g.fulls[0] ?? n}`).join("   ")}`,
        `queued  ${groups.slice(0, 5).map(([n, g]) => `${n} ${duration(g.queuedMs)}`).join("   ")}`,
      ]
    : ["", "", ""];

  return lines.map((line) => detailRow(line, inner));
}

/**
 * The repo view as screen rows: one row per repo with its check runs (count, run time, queue wait, failures), and for
 * the selected repo each group's exact share of its check time, then the full command of each of its slowest groups. Pure.
 */
export function renderRepos(list: readonly RepoSummary[], selected: number, view: TableView, message = "", sort?: SortState): string[] {
  const inner = view.width - 4;
  const body = Math.max(1, view.height - VIEW_CHROME);
  const m = markedCell(sort);
  const header = `${m("repo", 22, "repo", true)} ${m("runs", 5, "runs")} ${m("run time", 9, "run time")} ${m("queued", 9, "queued")} ${m("failed", 6, "failed")}  slowest group`;
  const page = { selected, offset: view.offset, body, inner, total: list.length, empty: "no check runs yet: they fill as `overbridge check` runs" };

  return [
    boxTop(`Stats by repo · ${view.windowLabel}${sort ? ` · ${sortTitle(sort, REPO_COLUMNS)}` : ""}`, view.width),
    boxRow(dim(fit(header, inner))),
    ...pageRows(list.slice(view.offset, view.offset + body).map(repoLine), page),
    ...repoDetails(list[selected], inner),
    footerRow(message, "b by workspace", inner),
    boxBottom(view.width, `${list.length} repo${list.length === 1 ? "" : "s"}`),
  ];
}


/** The rows on screen, tagged with what they are, so the renderer needs no cast. */
type PerfList =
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

/** The perf views that are not a list of history rows: the dashboard, the machine view and the check queue's views. */
const FIXED_KINDS: ReadonlySet<PerfList["kind"]> = new Set(["dashboard", "machine", "checks"]);

/** The chrome rows a list view spends on its header and footer; the rest is body. */
const CHROME: Partial<Record<PerfList["kind"], number>> = { workspace: SESSIONS_CHROME, human: HUMAN_CHROME, hooks: HOOKS_CHROME };

type KeysetOf = Parameters<typeof resolve>[0];

/** The key set each view answers to; the others take the sessions' keys. */
const KEYSETS: Partial<Record<View, KeysetOf>> = {
  dashboard: Keyset.perfDashboard,
  commands: Keyset.perfCommands,
  denials: Keyset.perfDenials,
  human: Keyset.perfHuman,
  errors: Keyset.perfErrors,
  hooks: Keyset.perfHooks,
  timeouts: Keyset.perfTimeouts,
  findings: Keyset.perfFindings,
  usage: Keyset.perfUsage,
  machine: Keyset.perfMachine,
  "mob review": Keyset.perfReviews,
  procs: Keyset.perfProcs,
};

type WindowDef = (typeof WINDOWS)[number];

type DashTables = DashboardView["tables"];

type MoveAction = typeof Action.Down | typeof Action.Up | typeof Action.Top | typeof Action.Bottom;

const isMove = (action: Action | undefined): action is MoveAction => action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom;

const isSortAction = (action: Action | undefined): action is typeof Action.Sort | typeof Action.SortNext | typeof Action.SortPrev | typeof Action.SortDir => action === Action.Sort || action === Action.SortNext || action === Action.SortPrev || action === Action.SortDir;

/** Epoch-relative start of a window, or 0 for the window with no start. */
const sinceMs = (w: WindowDef): number => (w.ms === undefined ? 0 : Date.now() - w.ms);

/** What a view that reads its own files keeps of them for one window, so a redraw does not reread them. */
class WindowCache<T> {
  private slot: { label: string; at: number; value: T } | undefined;

  constructor(private readonly maxAgeMs: number) {}

  get(w: WindowDef, build: (w: WindowDef) => T): T {
    if (!this.slot || this.slot.label !== w.label || Date.now() - this.slot.at > this.maxAgeMs) this.slot = { label: w.label, at: Date.now(), value: build(w) };

    return this.slot.value;
  }

  clear(): void {
    this.slot = undefined;
  }
}

/** The key of the sort in force for a list, or undefined for a list that has none. */
const sortKeyOf = (list: PerfList): string | undefined => (list.kind === "reviewers" ? "mob:reviewers" : list.kind === "review runs" ? "mob:runs" : FIXED_KINDS.has(list.kind) ? undefined : list.kind);

/** Leave the alternate screen and end the pane. */
function quit(): never {
  process.stdout.write(LEAVE_SCREEN);
  process.stdin.setRawMode?.(false);
  process.exit(0);
}

/** The state and behaviour of the @perf tab's pane. */
class PerfPane {
  private windowAt = 1;
  /** Until `w` is pressed in a check or call view, each of them keeps its own window (an hour for calls, a day for check runs). */
  private windowPicked = false;
  private selected = 0;
  private offset = 0;
  private scroll = 0;
  private grouping: Grouping = "workspace";
  private view: View = "dashboard";
  private source: CommandSource = "all";
  private commandFilter = initialFilter();

  /** The sort of each list view while the pane lives, by `sortKeyOf`; a view with none shows its default order. */
  private readonly sorts = new Map<string, SortState | undefined>([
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
  private readonly dashSorts = new Map<string, SortState>(DASH_DEFAULTS);
  private dashFocus: string | undefined;
  private reviewMode: "reviewers" | "runs" = "reviewers";
  private reviewRepo: string | undefined;
  private reviewWs: string | undefined;
  private views: PerfViews = loadPerf();
  private usage: UsageSnapshot | undefined = freshUsage(readUsage());
  private tree = false;
  private expanded = new Set<string>();
  private readonly checks = createChecksController();

  /** The hooks view reads the hook timing files, not perf.json. */
  private readonly hookCache = new WindowCache<HookView>(HOOKS_MAX_AGE_MS);

  /** The human view reads the local prompt store, not perf.json. */
  private readonly humanCache = new WindowCache<HumanInput[]>(HUMAN_MAX_AGE_MS);
  private humanQuery = "";
  private searching = false;
  private readonly timeoutCache = new WindowCache<TimeoutRow[]>(HOOKS_MAX_AGE_MS);
  private findingsMode: FindingsMode = "source";
  private readonly findingsCache = new WindowCache<FindingsView>(HOOKS_MAX_AGE_MS);
  private list: PerfList;
  private reloadedAtMs = Date.now();
  private reloading = false;
  private forceNext = false;
  private notice = "";
  private readonly painter = createPanePainter();
  /** The row set the errors view last marked seen. */
  private seenFor: unknown;

  constructor() {
    this.list = this.rows();
  }

  /** Take over the terminal, wire the keys, events and timers, and draw. */
  start(): void {
    process.stdout.write(ENTER_SCREEN);
    process.stdin.setRawMode?.(true);
    process.stdin.setEncoding("utf8");
    process.stdin.on("data", (data: string) => this.onData(data));
    onResize(process.stdout, () => this.draw(), () => this.painter.invalidate());
    this.watchServer();
    this.startTimers();
    this.draw();
  }

  /** A hidden tab reloads only now and then (shouldPoll); a `perf` event means the server wrote perf.json, so read it at once. */
  private watchServer(): void {
    const events = subscribeEvents({
      onChange: (key) => {
        if (key === "perf") this.showCached();
      },
      onReload: () => this.showCached(),
      onConnection: (up) => {
        if (up) this.showCached();
      },
    });

    setInterval(() => {
      if (shouldPoll(PERF_TAB, readView(), this.reloadedAtMs, Date.now(), events.live())) void this.reload(false);
    }, PERF_REFRESH_MS);
  }

  private startTimers(): void {
    // the check queue moves by the second, so its views re-read it on their own tick
    setInterval(() => {
      if (checksModeOf(this.view) === undefined || readView().focused !== PERF_TAB) return;
      this.checks.tick();
      this.draw();
    }, CHECKS_POLL_MS);

    // the process view samples itself while it is on screen and focused, and reads the server's sample otherwise
    setInterval(() => {
      if (this.view !== "procs") return;
      this.usage = readView().focused === PERF_TAB ? (sampleUsage(this.usage) ?? this.usage) : (freshUsage(readUsage()) ?? this.usage);
      this.keepSelection();
      this.draw();
    }, PROCS_REFRESH_MS);
  }

  private showCached(): void {
    const cached = readPerfCache();

    if (!cached) return;
    this.views = cached;
    this.list = this.rows();
    this.draw();
  }

  private windowDef(): WindowDef {
    return WINDOWS[this.windowAt]!;
  }

  private windowView(): WindowView {
    return this.views.windows[this.windowDef().label] ?? { workspaces: [], repos: [], dashboard: emptySummary(), commands: [], prs: [], cycles: [], pressure: emptyPressure(), stages: [], reclaims: [], denials: [], errors: [], reviews: [], usage: [] };
  }

  private hooks(): HookView {
    return this.hookCache.get(this.windowDef(), (w) => hookView(sinceMs(w)));
  }

  private humanRows(): HumanInput[] {
    return this.humanCache.get(this.windowDef(), (w) => readHumanRows(metaDir(), w.ms));
  }

  private timeouts(): TimeoutRow[] {
    return this.timeoutCache.get(this.windowDef(), (w) => timeoutView(sinceMs(w)));
  }

  private findings(): FindingsView {
    return this.findingsCache.get(this.windowDef(), (w) => findingsView(sinceMs(w)));
  }

  private reviewFilter() {
    return filterOf(this.reviewRepo, this.reviewWs);
  }

  private reviewList(): PerfList {
    const reviews = this.windowView().reviews;

    return this.reviewMode === "runs" ? { kind: "review runs", rows: runList(reviews, this.reviewFilter(), this.sorts.get("mob:runs")) } : { kind: "reviewers", rows: reviewerList(reviews, this.reviewFilter(), this.sorts.get("mob:reviewers")) };
  }

  private sessionRows(): PerfList {
    const w = this.windowView();

    return this.grouping === "repo" ? { kind: this.grouping, rows: sortRows(rankedRepos(w.repos), REPO_COLUMNS, this.sorts.get("repo")) } : { kind: this.grouping, rows: sortRows(ranked(w.workspaces), WORKSPACE_COLUMNS, this.sorts.get("workspace")) };
  }

  /** What builds the rows of each view; a view with none shows the sessions. */
  private builders(): Partial<Record<View, () => PerfList>> {
    const w = () => this.windowView();
    const sort = (key: string) => this.sorts.get(key);

    return {
      dashboard: () => ({ kind: "dashboard", rows: [] }),
      machine: () => ({ kind: "machine", rows: [] }),
      procs: () => ({ kind: "procs", rows: procRows(this.usage, { tree: this.tree, expanded: this.expanded, sort: sort("procs") }) }),
      usage: () => ({ kind: "usage", rows: listUsage(w().usage ?? [], sort("usage")) }),
      denials: () => ({ kind: "denials", rows: listDenials(w().denials, sort("denials")) }),
      human: () => ({ kind: "human", rows: listHuman(this.humanRows(), this.humanQuery, sort("human")) }),
      hooks: () => ({ kind: "hooks", rows: listHooks(this.hooks().rows, sort("hooks")) }),
      timeouts: () => ({ kind: "timeouts", rows: listTimeouts(this.timeouts(), sort("timeouts")) }),
      findings: () => ({ kind: "findings", rows: listFindings(findingRows(this.findings(), this.findingsMode), sort("findings")) }),
      errors: () => ({ kind: "errors", rows: listErrors(w().errors, sort("errors")) }),
      "mob review": () => this.reviewList(),
      commands: () => ({ kind: "commands", rows: filterCommands(listCommands(w().commands, this.source, sort("commands")), criteriaOf(this.commandFilter)) }),
    };
  }

  private rows(): PerfList {
    if (checksModeOf(this.view) !== undefined) return { kind: "checks", rows: [] };

    return (this.builders()[this.view] ?? (() => this.sessionRows()))();
  }

  /** The dashboard as lines, with its tables sorted and the focused one marked. */
  private dashboard(): DashboardView {
    const w = this.windowView();

    return dashboardView(w.dashboard, w.workspaces.length, w.commands, { prs: w.prs, cycles: w.cycles, pressure: w.pressure, idle: this.views.idle, idleDays: this.views.idleDays, stages: w.stages, reclaims: w.reclaims, denials: w.denials, sorts: this.dashSorts, focus: this.dashFocus });
  }

  /** Focus the table `step` away from the focused one (the first or last when none is), and scroll to it. */
  private focusTable(tables: DashTables, at: number, step: 1 | -1): void {
    const next = tables[at < 0 ? (step === 1 ? 0 : tables.length - 1) : (at + step + tables.length) % tables.length];

    if (!next) return;
    this.dashFocus = next.id;
    this.scroll = next.line;
  }

  /** Focus the next or previous table, or move the focused table's sort; the dashboard scrolls to the focused table. */
  private dashKey(action: Action): void {
    const tables = this.dashboard().tables;
    const at = tables.findIndex((t) => t.id === this.dashFocus);

    if (action === Action.NextTable || action === Action.PrevTable) {
      this.focusTable(tables, at, action === Action.NextTable ? 1 : -1);

      return;
    }

    const table = tables[at];

    if (!table) {
      this.notice = "tab picks a table to sort";

      return;
    }

    const current = this.dashSorts.get(table.id);
    const next = action === Action.SortNext ? stepColumn(current, table.columns, 1) : action === Action.SortPrev ? stepColumn(current, table.columns, -1) : flipDirection(current, table.columns);

    if (next) this.dashSorts.set(table.id, next);
    this.scroll = table.line;
  }

  /** Rebuild the list and keep the cursor on the same row (a workspace, command, group, process...), or the nearest one left. */
  private keepSelection(): void {
    const key = rowKeys(this.list)[this.selected];
    this.list = this.rows();
    this.selected = keepSelected(rowKeys(this.list), key, (k) => k, this.selected);
  }

  /** Move the sort of the list on screen by a sort key, keeping the cursor on its row. */
  private resort(action: Action): void {
    const list = this.list;
    const key = sortKeyOf(list);

    if (key === undefined || list.kind === "dashboard" || list.kind === "checks" || list.kind === "machine") return;
    const columns = sortColumns(list.kind);
    const presets = sortPresets(list.kind, this.reviewMode);
    const current = this.sorts.get(key);

    if (action === Action.SortNext) this.sorts.set(key, stepColumn(current, columns, 1));
    else if (action === Action.SortPrev) this.sorts.set(key, stepColumn(current, columns, -1));
    else if (action === Action.SortDir) this.sorts.set(key, flipDirection(current, columns));
    else if (presets) this.sorts.set(key, cyclePreset(current, columns, presets));

    this.keepSelection();
  }

  /** Back to the top of a rebuilt list. */
  private reset(): void {
    this.selected = this.offset = this.scroll = 0;
    this.list = this.rows();
  }

  /** The once-per-row-set mark of the errors view: a redraw would rewrite the seen file and wake every sidebar. */
  private markSeen(list: PerfList): void {
    if (this.seenFor === list) return;
    markErrorsSeen();
    this.seenFor = list;
  }

  /** The screen of a view that is not a scrolling list, or undefined for a list. */
  private fixedScreen(height: number, width: number, label: string): string[] | undefined {
    const w = this.windowView();

    switch (this.list.kind) {
      case "checks":
        return this.checks.lines(height, width);
      case "dashboard": {
        const lines = this.dashboard().lines;
        this.scroll = Math.max(0, Math.min(this.scroll, dashboardMaxOffset(lines.length, height)));

        return renderDashboard(lines, this.scroll, { height, width, windowLabel: label, message: this.notice });
      }

      case "machine":
        return renderMachine(w.machine, { height, width, windowLabel: label, message: this.notice, now: Date.now(), limits: w.limits });
      default:
        return undefined;
    }
  }

  private reviewState() {
    const sort = this.sorts.get(this.reviewMode === "runs" ? "mob:runs" : "mob:reviewers");

    return stateOf(this.reviewMode, sort, this.reviewRepo, this.reviewWs);
  }

  /** The screen of the list on screen. */
  private listScreen(height: number, width: number, label: string): string[] {
    const { selected, offset, notice, sorts } = this;
    const list = this.list;
    const w = this.windowView();

    switch (list.kind) {
      case "procs":
        return renderProcs(list.rows, { selected, offset }, { height, width, windowLabel: label, sort: sorts.get("procs"), message: notice }, { snapshot: this.usage, tree: this.tree, now: Date.now() });
      case "reviewers":
      case "review runs":
        return renderMobReview({ list, selected, offset, height, width, windowLabel: label, state: this.reviewState(), message: notice });
      case "usage":
        return renderUsage(list.rows, { selected, offset, height, width, windowLabel: label, windowMs: this.windowDef().ms, sort: sorts.get("usage"), message: notice, now: Date.now(), limits: w.limits });
      case "hooks":
        return renderHooks(this.hooks(), list.rows, { selected, offset, height, width, windowLabel: label, sort: sorts.get("hooks"), chrome: HOOKS_CHROME, message: notice });
      case "timeouts":
        return renderTimeouts(list.rows, { selected, offset }, { height, width, windowLabel: label, sort: sorts.get("timeouts"), message: notice });
      case "findings":
        return renderFindings(this.findings(), this.findingsMode, list.rows, { selected, offset, height, width, windowLabel: label, sort: sorts.get("findings"), chrome: VIEW_CHROME, message: notice });
      case "errors":
        this.markSeen(list);

        return renderErrors(list.rows, { selected, offset, height, width, windowLabel: label, sort: sorts.get("errors"), message: notice });
      case "human":
        return renderHuman(list.rows, { selected, offset }, { height, width, windowLabel: label, sort: sorts.get("human"), message: notice }, { query: this.humanQuery, searching: this.searching }, w.dashboard.human);
      case "denials":
        return renderDenials(list.rows, { selected, offset }, { height, width, windowLabel: label, sort: sorts.get("denials"), message: notice });
      case "commands":
        return renderCommands(list.rows, { selected, offset }, { height, width, windowLabel: label, sort: sorts.get("commands"), message: notice }, this.source, { note: filterNote(this.commandFilter), total: listCommands(w.commands, this.source, sorts.get("commands")).length });
      case "repo":
        return renderRepos(list.rows, selected, { offset, height, width, windowLabel: label }, notice, sorts.get("repo"));
      case "workspace":
        return renderPerf(list.rows, selected, { offset, height, width, windowLabel: label }, notice, sorts.get("workspace"));
      default:
        return [];
    }
  }

  private draw(): void {
    const height = process.stdout.rows ?? 24;
    const width = process.stdout.columns ?? 80;
    this.selected = Math.min(this.selected, Math.max(0, this.list.rows.length - 1));
    const label = this.windowDef().label;
    const fixed = this.fixedScreen(height, width, label);

    if (fixed) {
      this.painter.paint(frame(fixed, height, width));

      return;
    }

    const body = Math.max(1, height - (CHROME[this.list.kind] ?? VIEW_CHROME));

    if (this.selected < this.offset) this.offset = this.selected;

    if (this.selected >= this.offset + body) this.offset = this.selected - body + 1;
    this.painter.paint(frame(this.listScreen(height, width, label), height, width));
  }

  /** Ask the server for fresh views (`force`: a rebuild that starts now, for the user's `r`), else compute them here. */
  private async reload(force: boolean): Promise<void> {
    if (this.reloading) {
      // a forced rebuild asked for during another reload runs when that one ends
      this.forceNext ||= force;

      return;
    }

    this.reloading = true;
    this.reloadedAtMs = Date.now();

    try {
      const built = await serverRefreshPerf(force ? { force } : {});
      const next = built ? readPerfCache() : undefined;
      this.views = next ?? this.views;
      this.keepSelection();
      this.notice = next ? "" : built ? "perf.json unreadable: showing the last views" : "server unavailable: showing the last views";
    } catch (e) {
      // keep the last views on screen
      reportError("panes", e, { what: "stats reload" });
      this.notice = `reload failed: ${e instanceof Error ? e.message : String(e)}`;
    } finally {
      this.reloading = false;
    }

    this.draw();

    if (this.forceNext) {
      this.forceNext = false;
      await this.reload(true);
    }
  }

  private cycleWindow(): void {
    this.windowAt = (this.windowAt + 1) % WINDOWS.length;
  }

  private onData(data: string): void {
    for (const input of decodeInput(data)) {
      if (input.kind === "key") this.onKey(input.key);
    }

    this.draw();
  }

  /** Typing a search: every key is text until enter keeps it or escape clears it. */
  private typeSearch(key: string): void {
    if (key === "enter") this.searching = false;
    else if (key === "escape" || key === "ctrl-c") {
      this.searching = false;
      this.humanQuery = "";
    } else if (key === "\x7f" || key === "\b") this.humanQuery = [...this.humanQuery].slice(0, -1).join("");
    else if ([...key].length === 1 && key >= " ") this.humanQuery += key;

    this.reset();
  }

  private onKey(key: string): void {
    if (this.searching && this.view === "human") {
      this.typeSearch(key);

      return;
    }

    const action = resolve(KEYSETS[this.view] ?? Keyset.perfSessions, key);
    const handled = this.keyCore(action, key) || this.keyMove(action) || this.keyList(action, key) || this.keyMode(action, key) || this.keyProcs(action, key) || this.keyMisc(key);

    if (!handled) this.keyRefresh(action);
  }

  /** Quit, the view switch, and the check queue's views, which take every other key themselves. */
  private keyCore(action: Action | undefined, key: string): boolean {
    if (action === Action.Quit) quit();

    if (action === Action.View) {
      this.view = nextView(this.view);
      const mode = checksModeOf(this.view);

      if (mode !== undefined) {
        if (this.windowPicked) this.checks.setWindow(this.windowDef().label, this.windowDef().ms);
        this.checks.show(mode);
      }

      this.reset();

      return true;
    }

    const mode = checksModeOf(this.view);

    if (mode === undefined) return false;

    if (key === "w" && mode !== ChecksMode.Queue) {
      this.cycleWindow();
      this.windowPicked = true;
      this.checks.setWindow(this.windowDef().label, this.windowDef().ms);
      this.list = this.rows();
    } else this.checks.key(key);

    return true;
  }

  /** The dashboard's table and scroll keys, and the cursor moves of every list. */
  private keyMove(action: Action | undefined): boolean {
    const dashboard = this.view === "dashboard";

    if (dashboard && action !== undefined && DASH_KEYS.has(action)) {
      this.dashKey(action);

      return true;
    }

    if (!isMove(action)) return false;

    // Bottom overshoots on purpose: the draw clamps the scroll to the last line
    if (dashboard) this.scroll = action === Action.Down ? this.scroll + 1 : action === Action.Up ? this.scroll - 1 : action === Action.Top ? 0 : Number.MAX_SAFE_INTEGER;
    else this.selected = moveSelection(action, this.selected, this.list.rows.length);

    return true;
  }

  /** The command source and filter, the human search and the sort keys. */
  private keyList(action: Action | undefined, key: string): boolean {
    if (action === Action.Source && this.view === "commands") {
      this.source = nextOf(COMMAND_SOURCES, this.source);
      this.reset();

      return true;
    }

    if (this.view === "human" && action === Action.Filter) {
      this.searching = true;

      return true;
    }

    if (this.view === "commands" && (action === Action.Filter || key === "t")) {
      const next = action === Action.Filter ? nextKind(this.commandFilter, COMMAND_KINDS) : nextThreshold(this.commandFilter);

      this.notice = next === this.commandFilter ? "t sets the threshold of the slow filter" : "";
      this.commandFilter = next;
      this.reset();

      return true;
    }

    if (!isSortAction(action) || sortKeyOf(this.list) === undefined) return false;
    this.resort(action);

    return true;
  }

  /** The findings and mob review views' mode and filter keys. */
  private keyMode(action: Action | undefined, key: string): boolean {
    if (this.view === "findings" && action === Action.Enter) {
      this.findingsMode = FINDINGS_MODES[(FINDINGS_MODES.indexOf(this.findingsMode) + 1) % FINDINGS_MODES.length]!;
      this.reset();

      return true;
    }

    if (this.view !== "mob review" || !(action === Action.Source || action === Action.Enter || key === "b")) return false;
    const choices = filterChoices(this.windowView().reviews);

    if (action === Action.Source) this.reviewRepo = nextFilter(choices.repos, this.reviewRepo);
    else if (action === Action.Enter) this.reviewMode = this.reviewMode === "reviewers" ? "runs" : "reviewers";
    else this.reviewWs = nextFilter(choices.workspaces, this.reviewWs);
    this.reset();

    return true;
  }

  /** The process view's group expansion and tree toggle. */
  private keyProcs(action: Action | undefined, key: string): boolean {
    if (action === Action.Expand && this.list.kind === "procs") {
      const group = this.list.rows[this.selected]?.group;

      if (group !== undefined) {
        this.expanded = new Set(this.expanded.has(group) ? [...this.expanded].filter((g) => g !== group) : [...this.expanded, group]);
        this.keepSelection();
      }

      return true;
    }

    if (key !== "t" || this.view !== "procs") return false;
    this.tree = !this.tree;
    this.expanded = new Set();
    this.keepSelection();

    return true;
  }

  /** The grouping and window keys. */
  private keyMisc(key: string): boolean {
    if (key === "b" && this.view === "sessions") {
      this.grouping = this.grouping === "repo" ? "workspace" : "repo";
      this.reset();

      return true;
    }

    if (key !== "w") return false;
    // every window is in the views already
    this.cycleWindow();
    this.list = this.rows();

    return true;
  }

  private keyRefresh(action: Action | undefined): void {
    if (action !== Action.Refresh) return;

    if (this.view === "procs") {
      this.usage = sampleUsage(this.usage) ?? this.usage;
      this.keepSelection();

      return;
    }

    this.hookCache.clear();
    this.humanCache.clear();
    void this.reload(true);
  }
}

/** `overbridge perf`: the @perf tab's pane (shown as Stats). */
export async function perfPane() {
  guardPane("perf");
  new PerfPane().start();
  await new Promise(() => {});
}
