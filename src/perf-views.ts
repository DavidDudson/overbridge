import { tokenText } from "./context-stats";
import { Action, Keyset, legendOf } from "./keys";
import type { GroupTally, Summary, Tally } from "./history";
import { stageLabel, type StageTally } from "./stage-stats";
import { type ReclaimRow, reclaimLines } from "./reclaim-stats";
import { byCount, type DenialRow } from "./denial";
import { humanLines } from "./human-stats";
import { activeMs, ago, checkTotals, type CommandRow, cycleLines, denialTableLines, stageTableLines, duration, extraLines, formatTokens, pct, percent, pressureLines, prLines, tokenLines, topGroups, topSkillTokens } from "./history-report";
import type { CheckPressure } from "./check-pressure";
import type { IdleWorkspace } from "./idle-workspaces";
import { formatUsd } from "./prices";
import type { CycleRow, PrRow } from "./pr-stats";
import { DASH_DEFAULTS } from "./stats-defaults";
import { type Column, ColumnKind, markCell, type SortState, sortRows, sortTitle } from "./table-sort";
import { bold, boxBottom, boxRow, boxTop, colorize, dim, fit, inverse } from "./term";

/** Rows a list view's frame uses besides its body. */
export const VIEW_CHROME = 7;

/** The workspace table has more detail rows than the other views: the waits apart from tokens, and the stages. */
export const SESSIONS_CHROME = VIEW_CHROME + 3;

/** Rows the dashboard frame uses besides its body: top border, legend, bottom border. */
const DASHBOARD_CHROME = 3;

/** The Stats tab's views, in the order `v` cycles them. */
export const VIEWS = ["dashboard", "sessions", "usage", "machine", "commands", "denials", "human", "errors", "hooks", "timeouts", "mob review", "findings", "procs", "checks", "check runs", "bash calls", "repl calls", "tool calls"] as const;

export type View = (typeof VIEWS)[number];

/** The view after `view`. */
export const nextView = (view: View): View => VIEWS[(VIEWS.indexOf(view) + 1) % VIEWS.length]!;

const BAR_WIDTH_CELLS = 20;

/** A bar `BAR_WIDTH_CELLS` cells wide filled to `part` of `whole`. */
function bar(part: number, whole: number): string {
  const cells = whole > 0 ? Math.round((Math.min(part, whole) / whole) * BAR_WIDTH_CELLS) : 0;

  return "█".repeat(cells) + "░".repeat(BAR_WIDTH_CELLS - cells);
}

const byMs = <T extends Tally>(o: Partial<Record<string, T>>): [string, T][] => Object.entries(o).flatMap(([k, t]): [string, T][] => (t ? [[k, t]] : [])).sort(([a, x], [b, y]) => y.ms - x.ms || y.count - x.count || a.localeCompare(b));

const mean = (t: Tally) => (t.count > 0 ? t.ms / t.count : 0);

const section = (title: string) => bold(title);

/** One stat row: name, count, total time, share of `total` and mean. */
const tallyRow = (name: string, nameWidth: number, t: Tally, total: number) => `  ${name.slice(0, nameWidth).padEnd(nameWidth)} ${String(t.count).padStart(6)} ${duration(t.ms).padStart(8)} ${pct(t.ms, total).padStart(6)} ${duration(mean(t)).padStart(8)}`;

type NamedTally = [string, Tally];

const TALLY_COLUMNS: readonly Column<NamedTally>[] = [
  { id: "name", label: "name", kind: ColumnKind.String, value: ([n]) => n },
  { id: "calls", label: "calls", kind: ColumnKind.Count, value: ([, t]) => t.count },
  { id: "time", label: "time", kind: ColumnKind.Duration, value: ([, t]) => t.ms },
  { id: "share", label: "share", kind: ColumnKind.Number, value: ([, t]) => t.ms },
  { id: "mean", label: "mean", kind: ColumnKind.Duration, value: ([, t]) => mean(t) },
];

const CHECK_COLUMNS: readonly Column<[string, GroupTally]>[] = [
  { id: "name", label: "name", kind: ColumnKind.String, value: ([n]) => n },
  { id: "runs", label: "runs", kind: ColumnKind.Count, value: ([, g]) => g.count },
  { id: "time", label: "time", kind: ColumnKind.Duration, value: ([, g]) => g.ms },
  { id: "mean", label: "mean", kind: ColumnKind.Duration, value: ([, g]) => mean(g) },
  { id: "failed", label: "failed", kind: ColumnKind.Count, value: ([, g]) => g.failed },
  { id: "queued", label: "queued", kind: ColumnKind.Duration, value: ([, g]) => g.queuedMs },
];

const SKILL_COLUMNS: readonly Column<NamedTally>[] = [
  { id: "name", label: "name", kind: ColumnKind.String, value: ([n]) => n },
  { id: "runs", label: "runs", kind: ColumnKind.Count, value: ([, t]) => t.count },
];

type SkillTokens = ReturnType<typeof topSkillTokens>[number];

const SKILL_TOKEN_COLUMNS: readonly Column<SkillTokens>[] = [
  { id: "name", label: "name", kind: ColumnKind.String, value: ([n]) => n },
  { id: "turns", label: "turns", kind: ColumnKind.Count, value: ([, k]) => k.turns },
  { id: "tokens", label: "tokens", kind: ColumnKind.Count, value: ([, k]) => k.tokens },
  { id: "cost", label: "cost", kind: ColumnKind.Number, value: ([, k]) => (k.priced ? k.usd : undefined) },
];

const STAGE_COLUMNS: readonly Column<StageTally>[] = [
  { id: "stage", label: "stage", kind: ColumnKind.String, value: (s) => stageLabel(s.stage) },
  { id: "in", label: "in", kind: ColumnKind.Count, value: (s) => s.entries },
  { id: "wall", label: "wall", kind: ColumnKind.Duration, value: (s) => s.wallMs },
  { id: "turns", label: "turns", kind: ColumnKind.Count, value: (s) => s.turns },
  { id: "turn time", label: "turn time", kind: ColumnKind.Duration, value: (s) => s.turnMs },
  { id: "tokens", label: "tokens", kind: ColumnKind.Count, value: (s) => s.inputTokens + s.outputTokens + s.subagentTokens },
  { id: "cost", label: "cost", kind: ColumnKind.Number, value: (s) => s.costUsd + s.subagentCostUsd },
  { id: "checks", label: "checks", kind: ColumnKind.Count, value: (s) => s.checks },
  { id: "wait", label: "wait", kind: ColumnKind.Duration, value: (s) => s.externalWaitMs },
];

const RECLAIM_COLUMNS: readonly Column<ReclaimRow>[] = [
  { id: "workspace", label: "workspace", kind: ColumnKind.String, value: (r) => r.ws },
  { id: "reclaims", label: "reclaims", kind: ColumnKind.Count, value: (r) => r.count },
  { id: "cpu", label: "cpu", kind: ColumnKind.Count, value: (r) => r.cpu },
  { id: "memory", label: "memory", kind: ColumnKind.Count, value: (r) => r.memory },
  { id: "asleep", label: "asleep", kind: ColumnKind.Duration, value: (r) => r.sleptMs },
  { id: "last", label: "last", kind: ColumnKind.Duration, value: (r) => r.lastAt },
];

const PR_COLUMNS: readonly Column<PrRow>[] = [
  // the number is zero-padded so #12 sorts after #2 as text
  { id: "pr", label: "pr", kind: ColumnKind.String, value: (p) => `${p.repo}#${String(p.number).padStart(6, "0")}` },
  { id: "state", label: "state", kind: ColumnKind.String, value: (p) => p.state },
  { id: "workspace", label: "workspace", kind: ColumnKind.String, value: (p) => p.ws },
  { id: "turns", label: "turns", kind: ColumnKind.Count, value: (p) => p.turns },
  { id: "cost", label: "cost", kind: ColumnKind.Number, value: (p) => p.costUsd },
  { id: "reruns", label: "reruns", kind: ColumnKind.Count, value: (p) => p.checkReruns },
  { id: "open→merge", label: "open→merge", kind: ColumnKind.Duration, value: (p) => p.openToMergeMs },
];

const CYCLE_COLUMNS: readonly Column<CycleRow>[] = [
  { id: "workspace", label: "workspace", kind: ColumnKind.String, value: (c) => c.ws },
  { id: "first commit", label: "first commit", kind: ColumnKind.Duration, value: (c) => c.toFirstCommitMs },
  { id: "pr", label: "→PR", kind: ColumnKind.Duration, value: (c) => c.toPrMs },
  { id: "merge", label: "→merge", kind: ColumnKind.Duration, value: (c) => c.toMergeMs },
  { id: "total", label: "total", kind: ColumnKind.Duration, value: (c) => c.totalMs },
];

const IDLE_COLUMNS: readonly Column<IdleWorkspace>[] = [
  { id: "workspace", label: "workspace", kind: ColumnKind.String, value: (w) => w.ws },
  { id: "idle", label: "idle", kind: ColumnKind.Duration, value: (w) => w.idleDays },
];

/** A sortable table on the dashboard: where its section starts, so the pane can scroll to it, and its columns. */
interface DashTable {
  id: string;
  line: number;
  columns: readonly Column<never>[];
}

/** The dashboard's lines and the tables in them, in order, for the pane's focus and scrolling. */
export interface DashboardView {
  lines: string[];
  tables: DashTable[];
}

/** Extras the dashboard shows beyond the summary: PRs, cycles, queue pressure and idle claims. */
export interface DashboardExtra {
  prs?: readonly PrRow[];
  cycles?: readonly CycleRow[];
  pressure?: CheckPressure;
  idle?: readonly IdleWorkspace[];
  idleDays?: number;
  stages?: readonly StageTally[];
  /** Workspaces whose build and test processes the reclaimer force-stopped. */
  reclaims?: readonly ReclaimRow[];
  denials?: readonly DenialRow[];
  /** The sort of each table by `DashTable.id`; a table with none shows its default order. */
  sorts?: ReadonlyMap<string, SortState>;
  /** The table the sort keys act on; its title is marked. */
  focus?: string;
}

/** The dashboard as plain lines (colour aside): totals, where Claude's time went, then the top tools, Bash classes, checks, skills and slowest commands. */
export const dashboardLines = (s: Summary, workspaces: number, commands: readonly CommandRow[], extra: DashboardExtra = {}): string[] => dashboardView(s, workspaces, commands, extra).lines;

interface DashCtx {
  s: Summary;
  workspaces: number;
  commands: readonly CommandRow[];
  extra: DashboardExtra;
  checks: ReturnType<typeof checkTotals>;
  active: number;
}

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

/** The header-cell marker for a table's sort. */
const markHeader = (state: SortState | undefined) => (label: string, padded: string, id: string) => markCell(padded, label, state, id);

/** The dashboard's lines and sortable tables as its sections add them. */
class DashBuilder {
  readonly lines: string[] = [];
  readonly tables: DashTable[] = [];
  readonly extra: DashboardExtra;

  constructor(extra: DashboardExtra) {
    this.extra = extra;
  }

  /**
   * Start a sortable table: its title (marked when focused, with the sort in force) and the first `limit` of `rows` in that
   * sort. `rows` are in the table's default order and all of them take part in the sort, so another column shows its own
   * extremes and not a reordering of the default top. An empty table is not focusable.
   */
  open<T>(id: string, title: string, columns: readonly Column<T>[], rows: readonly T[], limit = rows.length) {
    const state = this.extra.sorts?.get(id) ?? DASH_DEFAULTS.get(id);
    const by = sortTitle(state, columns);

    if (rows.length) this.tables.push({ id, line: this.lines.length, columns });
    this.lines.push(section(`${this.extra.focus === id ? "▸ " : ""}${title}${by ? ` · ${by}` : ""}`));

    return { rows: sortRows(rows, columns, state).slice(0, limit), state };
  }

  /** `rows` under the section's title, each indented. */
  indent(rows: readonly string[]) {
    for (const l of rows) this.lines.push(`  ${l}`);
  }
}

type DashSection = (b: DashBuilder, c: DashCtx) => void;

// a window can hold only waiting, such as a PR in review, which still shows as stage time
const noHistory = ({ s, checks, commands, extra }: DashCtx) => s.turns === 0 && s.sessions === 0 && s.toolMs === 0 && checks.count === 0 && commands.length === 0 && !extra.stages?.length && !extra.reclaims?.length && !extra.denials?.length;

const totalsSection: DashSection = (b, { s, workspaces, checks }) => {
  b.lines.push(section("Totals"));
  b.lines.push(`  ${plural(workspaces, "workspace")} · ${plural(s.sessions, "session start")} · ${plural(s.turns, "turn")} · ${duration(s.turnMs)} in turns · ${plural(checks.count, "check run")} (${duration(checks.ms)})`);
  b.lines.push("");
};

const timeSection: DashSection = (b, { s, active }) => {
  b.lines.push(section("Where Claude's time went"));

  for (const [name, ms] of [["model", s.modelMs], ["tools", s.toolMs], ["permission", s.permissionMs], ["question", s.questionMs], ["idle", s.idleMs]] as const) {
    b.lines.push(`  ${name.padEnd(11)} ${bar(ms, active)} ${pct(ms, active).padStart(6)} ${duration(ms).padStart(8)}`);
  }

  for (const l of humanLines(s.human)) b.lines.push(dim(`  ${l}`));
  b.lines.push(dim(`  blocked on the user: permission + question = ${duration(s.blockedMs)} (${plural(s.permissions, "prompt")}, ${plural(s.questions, "question")}); idle: turn over, waiting for more work`));

  if (s.awayMs > 0) b.lines.push(dim(`  away ${duration(s.awayMs)} (gaps over 30m, not counted)`));
  b.lines.push(dim(`  ${plural(s.toolCalls, "tool call")}, ${s.turns ? (s.toolCalls / s.turns).toFixed(1) : "0"} per turn, most ${s.maxCallsPerTurn} in one turn`));
};

const costSection: DashSection = (b, { s }) => {
  if (s.tokens.calls) {
    b.lines.push("");
    b.lines.push(section("Tokens"));
    b.lines.push(...tokenLines(s));
  }

  const more = extraLines(s);

  if (more.length) {
    b.lines.push("");
    b.lines.push(section("Cost, compaction, subagents"));
    b.lines.push(...more);
  }
};

const skillTokensSection: DashSection = (b, { s }) => {
  const skillTokens = topSkillTokens(s);

  if (!skillTokens.length) return;
  b.lines.push("");

  for (const [name, k] of b.open("skill tokens", "Top skills by tokens", SKILL_TOKEN_COLUMNS, skillTokens, 8).rows) b.lines.push(`  ${name.slice(0, 28).padEnd(28)} ${String(k.turns).padStart(4)} turns ${formatTokens(k.tokens).padStart(7)} tokens ${k.priced ? formatUsd(k.usd).padStart(8) : "     n/a"}`);
};

const toolsSection: DashSection = (b, { s }) => {
  const tools = byMs(s.tools);
  const toolTotal = tools.reduce((n, [, t]) => n + t.ms, 0);

  b.lines.push("");
  const toolTable = b.open("tools", "Time in each tool", TALLY_COLUMNS, tools, 10);
  const m = markHeader(toolTable.state);

  if (!tools.length) b.lines.push(dim("  none yet"));
  else b.lines.push(dim(`  ${m("tool", "tool".padEnd(18), "name")} ${m("calls", "calls".padStart(6), "calls")} ${m("time", "time".padStart(8), "time")} ${m("share", "share".padStart(6), "share")} ${m("mean", "mean".padStart(8), "mean")}`));

  for (const [name, t] of toolTable.rows) b.lines.push(tallyRow(name, 18, t, toolTotal));
};

const bashSection: DashSection = (b, { s }) => {
  const bash = byMs(s.bash);

  if (!bash.length) return;
  b.lines.push("");
  const bashTotal = bash.reduce((n, [, x]) => n + x.ms, 0);

  for (const [cls, t] of b.open("bash", "Bash by kind", TALLY_COLUMNS, bash).rows) b.lines.push(tallyRow(cls, 18, t, bashTotal));
};

const checksSection: DashSection = (b, { s, checks }) => {
  const groups = topGroups(s.groups);

  if (!groups.length) return;
  b.lines.push("");

  for (const [name, g] of b.open("checks", "Checks", CHECK_COLUMNS, groups, 6).rows) b.lines.push(`${tallyRow(name, 18, g, checks.ms)}${g.failed ? colorize(`  ${g.failed} failed`, "red") : ""}${g.queuedMs > 0 ? dim(`  queued ${duration(g.queuedMs)}`) : ""}`);
};

const skillsSection: DashSection = (b, { s }) => {
  const skills = byMs(s.skills);

  if (!skills.length) return;
  b.lines.push("");

  for (const [name, t] of b.open("skills", "Skills", SKILL_COLUMNS, skills.sort(([, a], [, x]) => x.count - a.count), 8).rows) b.lines.push(`  ${name.slice(0, 32).padEnd(32)} ${String(t.count).padStart(4)}×`);
};

const stagesSection: DashSection = (b, { extra }) => {
  if (!extra.stages?.length) return;
  b.lines.push("");
  const stageTable = b.open("stages", "Time per stage", STAGE_COLUMNS, extra.stages);
  const sm = markHeader(stageTable.state);

  b.lines.push(dim(`  ${sm("stage", "stage".padEnd(13), "stage")} ${sm("in", "in".padStart(4), "in")}      ${sm("wall", "wall".padStart(7), "wall")} ${"share".padStart(5)}  turns, turn time, tokens, cost, checks, waiting on others`));
  b.indent(stageTableLines(stageTable.rows));
};

const reclaimsSection: DashSection = (b, { extra }) => {
  if (!extra.reclaims?.length) return;
  b.lines.push("");
  b.indent(reclaimLines(b.open("reclaims", "Reclaimed (a workspace held most of the machine; its builds were stopped)", RECLAIM_COLUMNS, extra.reclaims, 12).rows));
};

const denialsSection: DashSection = (b, { extra }) => {
  if (!extra.denials?.length) return;
  b.lines.push("");
  b.indent(denialTableLines(b.open("denials", "Tool denials (the denials view has every case)", DENIAL_COLUMNS, extra.denials, 8).rows));
};

const prsSection: DashSection = (b, { extra }) => {
  if (!extra.prs?.length) return;
  b.lines.push("");
  b.indent(prLines(b.open("prs", "Pull requests", PR_COLUMNS, extra.prs, 12).rows));
};

const cyclesSection: DashSection = (b, { extra }) => {
  if (!extra.cycles?.length) return;
  b.lines.push("");
  b.indent(cycleLines(b.open("cycles", "Cycle time per item", CYCLE_COLUMNS, extra.cycles, 12).rows));
};

const pressureSection: DashSection = (b, { extra }) => {
  const pressure = extra.pressure ? pressureLines(extra.pressure) : [];

  if (!pressure.length) return;
  b.lines.push("");
  b.lines.push(section("Check queue pressure"));
  b.indent(pressure);
};

const idleSection: DashSection = (b, { extra }) => {
  if (!extra.idle?.length) return;
  b.lines.push("");

  for (const w of b.open("idle", `Idle claims (no turn in ${extra.idleDays ?? 7}+ days): icebox candidates`, IDLE_COLUMNS, extra.idle, 12).rows) b.lines.push(`  ${w.ws.slice(0, 28).padEnd(28)} idle ${w.idleDays}d${w.lastTurnAt === undefined ? " (never had a turn)" : ""}`);
};

const commandsSection: DashSection = (b, { commands }) => {
  if (!commands.length) return;
  b.lines.push("");

  for (const c of b.open("commands", "Slowest commands (by worst run)", COMMAND_COLUMNS, [...commands].sort((a, x) => x.maxMs - a.maxMs), 5).rows) b.lines.push(`  ${c.label.slice(0, 28).padEnd(28)} ${c.source.padEnd(5)} ${c.cls.padEnd(9)} worst ${duration(c.maxMs).padStart(7)}  ${c.count}×`);
};

const DASH_SECTIONS: readonly DashSection[] = [totalsSection, timeSection, costSection, skillTokensSection, toolsSection, bashSection, checksSection, skillsSection, stagesSection, reclaimsSection, denialsSection, prsSection, cyclesSection, pressureSection, idleSection, commandsSection];

/** `dashboardLines` with the sortable tables in it: each is sorted by `extra.sorts`, and `extra.focus` marks one. */
export function dashboardView(s: Summary, workspaces: number, commands: readonly CommandRow[], extra: DashboardExtra = {}): DashboardView {
  const b = new DashBuilder(extra);
  const ctx: DashCtx = { s, workspaces, commands, extra, checks: checkTotals(s), active: activeMs(s) };

  if (noHistory(ctx)) {
    return { lines: [dim("no history yet: it fills as Claude and checks run")], tables: b.tables };
  }

  for (const run of DASH_SECTIONS) run(b, ctx);

  return { lines: b.lines, tables: b.tables };
}

/** The dashboard's `lines` as screen rows, scrolled by `offset`. */
export function renderDashboard(lines: readonly string[], offset: number, frame: ViewFrame): string[] {
  const inner = frame.width - 4;
  const body = Math.max(1, frame.height - DASHBOARD_CHROME);
  const rows: string[] = [boxTop(`Stats dashboard · ${frame.windowLabel}`, frame.width)];

  for (let i = 0; i < body; i++) rows.push(boxRow(fit(lines[offset + i] ?? "", inner)));
  rows.push(footerRow(frame.message, `${legendOf(Keyset.perfDashboard, { [Action.Down]: "scroll", [Action.Refresh]: "reload" })}   w window`, inner));
  rows.push(boxBottom(frame.width, `${lines.length} lines`));

  return rows;
}

/** Longest dashboard scroll for a height, so the pane can clamp the offset. */
export const dashboardMaxOffset = (lineCount: number, height: number) => Math.max(0, lineCount - Math.max(1, height - DASHBOARD_CHROME));

export type CommandSource = "all" | "bash" | "check";

export const COMMAND_SOURCES: readonly CommandSource[] = ["all", "bash", "check"];

/** The denials view's columns: what the header cells are and how each sorts. */
export const DENIAL_COLUMNS: readonly Column<DenialRow>[] = [
  { id: "from", label: "from", kind: ColumnKind.String, value: (r) => r.source },
  { id: "rule", label: "rule", kind: ColumnKind.String, value: (r) => r.rule },
  { id: "count", label: "count", kind: ColumnKind.Count, value: (r) => r.count },
  { id: "ws", label: "ws", kind: ColumnKind.Count, value: (r) => r.workspaces.length },
  { id: "last", label: "last seen", kind: ColumnKind.Duration, value: (r) => r.lastAt },
];

/** The columns `s` steps through, in order. */
export const DENIAL_PRESETS: readonly string[] = ["count", "last", "ws"];

/** The sort the view starts in: most refused first. */
export const DENIAL_DEFAULT: SortState = { column: "count", desc: true };

/** The rows ordered by `sort`; equal rows keep the default order (most refused, newest, rule). */
export function listDenials(rows: readonly DenialRow[], sort: SortState | undefined = DENIAL_DEFAULT): DenialRow[] {
  return sortRows([...rows].sort(byCount), DENIAL_COLUMNS, sort);
}

const meanMs = (r: CommandRow) => (r.count ? r.ms / r.count : 0);

/** Mean context a run added; undefined when no run was measured (a check run, or no `context` record for its turn). */
const meanCtx = (r: CommandRow) => (r.ctxN ? Math.round(r.ctx / r.ctxN) : undefined);

const ctxCell = (r: CommandRow) => (r.ctxN ? `+${tokenText(meanCtx(r))}` : "-");

/** The commands view's columns: what the header cells are and how each sorts. */
export const COMMAND_COLUMNS: readonly Column<CommandRow>[] = [
  { id: "command", label: "command", kind: ColumnKind.String, value: (r) => r.label },
  { id: "from", label: "from", kind: ColumnKind.String, value: (r) => r.source },
  { id: "kind", label: "kind", kind: ColumnKind.String, value: (r) => r.cls },
  { id: "runs", label: "runs", kind: ColumnKind.Count, value: (r) => r.count },
  { id: "total", label: "total", kind: ColumnKind.Duration, value: (r) => r.ms },
  { id: "mean", label: "mean", kind: ColumnKind.Duration, value: meanMs },
  { id: "worst", label: "worst", kind: ColumnKind.Duration, value: (r) => r.maxMs },
  { id: "context", label: "context", kind: ColumnKind.Number, value: meanCtx },
  { id: "fail", label: "fail", kind: ColumnKind.Count, value: (r) => r.failed },
];

/** The columns `s` steps through, in order. */
export const COMMAND_PRESETS: readonly string[] = ["total", "runs", "worst", "mean", "context"];

/** The sort the view starts in: the slowest single run first (see `stats-defaults.ts`). */
export const COMMAND_DEFAULT: SortState = { column: "worst", desc: true };

export const nextOf = <T>(all: readonly T[], v: T): T => all[(all.indexOf(v) + 1) % all.length]!;

/** The rows to list: only `source`, ordered by `sort`. Equal rows keep the base order: most total time, then label. */
export function listCommands(rows: readonly CommandRow[], source: CommandSource, sort: SortState | undefined = COMMAND_DEFAULT): CommandRow[] {
  const base = rows.filter((r) => source === "all" || r.source === source).sort((a, b) => b.ms - a.ms || a.label.localeCompare(b.label));

  return sortRows(base, COMMAND_COLUMNS, sort);
}

/** Where a view is drawn: its size, what its title says of the time window, and the sort and message it shows. */
export interface ViewFrame {
  height: number;
  width: number;
  windowLabel: string;
  sort?: SortState | undefined;
  message?: string | undefined;
}

/** The selected row of a list view, and the first row shown. */
export interface ListCursor {
  selected: number;
  offset: number;
}

/** The status row: `message` when there is one, else the key legend. */
const footerRow = (message: string | undefined, legend: string, inner: number) => boxRow(message ? bold(fit(message, inner)) : dim(fit(legend, inner)));

/** `lines` as rows, the selected one inverted. */
const selectableRows = (lines: readonly string[], cursor: ListCursor, inner: number): string[] =>
  lines.map((line, i) => {
    const text = fit(line, inner);

    return boxRow(cursor.offset + i === cursor.selected ? inverse(text) : text);
  });

/** Blank rows after `shown` up to `body`; the first carries `emptyNote` when the list has no rows at all. */
const fillerRows = (shown: number, body: number, inner: number, emptyNote: string | undefined): string[] => Array.from({ length: Math.max(0, body - shown) }, (_, i) => boxRow(emptyNote !== undefined && i === 0 ? dim(fit(emptyNote, inner)) : fit("", inner)));

const denialDetail = (d: DenialRow | undefined, total: number, now: number): string[] => [
  d ? `why     ${d.reason}` : "",
  d ? `what    ${d.tools.join(", ")}${d.commandClasses.length ? ` (${d.commandClasses.join(", ")})` : ""}, ${percent(d.count, total)}% of the listed denials, first seen ${ago(now - d.firstAt)} ago` : "",
  d ? `in      ${d.workspaces.join(", ")}` : "",
];

/** The tool denials view as screen rows: one row per case; the selected row's reason, tools and workspaces show below. */
export function renderDenials(list: readonly DenialRow[], cursor: ListCursor, frame: ViewFrame, now = Date.now()): string[] {
  const { sort } = frame;
  const inner = frame.width - 4;
  const body = Math.max(1, frame.height - VIEW_CHROME);
  const mark = (label: string, padded: string, id: string) => markCell(padded, label, sort, id);
  const header = `${mark("from", "from".padEnd(10), "from")} ${mark("rule", "rule".padEnd(56), "rule")} ${mark("count", "count".padStart(6), "count")}  ${mark("ws", "ws".padStart(6), "ws")}  ${markCell("last seen", "last seen", sort, "last", true)}`;
  const visible = list.slice(cursor.offset, cursor.offset + body);
  const total = list.reduce((n, r) => n + r.count, 0);
  const emptyNote = list.length === 0 ? "no denials: the guard, the permission classifier and your rejections are recorded as they happen" : undefined;

  return [
    boxTop(`Tool denials · ${frame.windowLabel} · ${sortTitle(sort, DENIAL_COLUMNS) || "default order"}`, frame.width),
    boxRow(dim(fit(header, inner))),
    ...selectableRows(denialTableLines(visible, now), cursor, inner),
    ...fillerRows(visible.length, body, inner, emptyNote),
    ...denialDetail(list[cursor.selected], total, now).map((t) => boxRow(fit(t, inner))),
    footerRow(frame.message, `${legendOf(Keyset.perfDenials, { [Action.Sort]: "order", [Action.Refresh]: "reload" })}   w window`, inner),
    boxBottom(frame.width, `${plural(list.length, "case")}, ${plural(total, "denial")}`),
  ];
}

const commandLine = (c: CommandRow): string => `${c.label.slice(0, 28).padEnd(28)} ${c.source.padEnd(5)} ${c.cls.padEnd(9)} ${String(c.count).padStart(5)} ${duration(c.ms).padStart(8)} ${duration(meanMs(c)).padStart(8)} ${duration(c.maxMs).padStart(8)} ${ctxCell(c).padStart(8)} ${String(c.failed).padStart(4)}`;

/** The full command a row stands for: only a check run keeps it; Bash history stores the leading words. */
const commandFull = (c: CommandRow): string => {
  if (c.fulls.length) return `full    ${c.fulls.join("   ")}`;

  return c.source === "bash" ? "full    not kept: Bash history stores only the leading words" : "";
};

const commandDetail = (c: CommandRow | undefined, total: number): string[] => [
  c ? `what    ${c.source === "bash" ? "Claude Bash call" : "overbridge check run"}, kind ${c.cls}, ${percent(c.ms, total)}% of the listed time${c.queuedMs > 0 ? `, queued ${duration(c.queuedMs)}` : ""}` : "",
  c ? commandFull(c) : "",
  c && c.failed > 0 ? colorize(`failed  ${c.failed} of ${c.count} runs`, "red") : "",
];

/** The commands view as screen rows; the selected row's whole command (check runs only) and queue wait show below. */
export function renderCommands(list: readonly CommandRow[], cursor: ListCursor, frame: ViewFrame, source: CommandSource, filter: { note: string; total: number } = { note: "", total: list.length }): string[] {
  const { sort } = frame;
  const inner = frame.width - 4;
  const body = Math.max(1, frame.height - VIEW_CHROME);
  const mark = (label: string, padded: string, id: string) => markCell(padded, label, sort, id);
  const header = `${mark("command", "command".padEnd(28), "command")} ${mark("from", "from".padEnd(5), "from")} ${mark("kind", "kind".padEnd(9), "kind")} ${mark("runs", "runs".padStart(5), "runs")} ${mark("total", "total".padStart(8), "total")} ${mark("mean", "mean".padStart(8), "mean")} ${mark("worst", "worst".padStart(8), "worst")} ${mark("context", "context".padStart(8), "context")} ${mark("fail", "fail".padStart(4), "fail")}`;
  const visible = list.slice(cursor.offset, cursor.offset + body);
  const total = list.reduce((n, r) => n + r.ms, 0);
  const emptyNote = list.length === 0 ? (filter.note ? `no commands match ${filter.note}` : "no commands yet: they fill as Claude runs Bash and `overbridge check` runs") : undefined;
  const filtered = filter.note ? ` · ${filter.note} · ${list.length} of ${filter.total}` : "";

  return [
    boxTop(`Commands · ${frame.windowLabel} · ${source} · ${sortTitle(sort, COMMAND_COLUMNS) || "default order"}${filtered}`, frame.width),
    boxRow(dim(fit(header, inner))),
    ...selectableRows(visible.map(commandLine), cursor, inner),
    ...fillerRows(visible.length, body, inner, emptyNote),
    ...commandDetail(list[cursor.selected], total).map((t) => boxRow(fit(t, inner))),
    footerRow(frame.message, `${legendOf(Keyset.perfCommands, { [Action.Source]: "from", [Action.Sort]: "order", [Action.Refresh]: "reload" })}   t threshold   w window`, inner),
    boxBottom(frame.width, plural(list.length, "command")),
  ];
}
