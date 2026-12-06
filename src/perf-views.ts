import { Action, Keyset, legendOf } from "./keys";
import type { Summary, Tally } from "./history";
import type { StageTally } from "./stage-stats";
import { type ReclaimRow, reclaimLines } from "./reclaim-stats";
import { byCount, type DenialRow } from "./denial";
import { activeMs, ago, checkTotals, type CommandRow, cycleLines, denialTableLines, stageTableLines, duration, extraLines, formatTokens, pct, percent, pressureLines, prLines, tokenLines, topGroups, topSkillTokens } from "./history-report";
import type { CheckPressure } from "./check-pressure";
import type { IdleWorkspace } from "./idle-workspaces";
import { formatUsd } from "./prices";
import type { CycleRow, PrRow } from "./pr-stats";
import { type Column, ColumnKind, markCell, type SortState, sortRows, sortTitle } from "./table-sort";
import { bold, boxBottom, boxRow, boxTop, colorize, dim, fit, inverse } from "./term";

/** Rows a list view's frame uses besides its body. */
export const VIEW_CHROME = 7;

/** The workspace table has more detail rows than the other views: the waits apart from tokens, and the stages. */
export const SESSIONS_CHROME = VIEW_CHROME + 3;

/** Rows the dashboard frame uses besides its body: top border, legend, bottom border. */
const DASHBOARD_CHROME = 3;

/** The Stats tab's views, in the order `v` cycles them. */
export const VIEWS = ["dashboard", "sessions", "commands", "denials", "mob review", "procs", "checks", "check runs", "bash calls", "repl calls", "tool calls"] as const;

export type View = (typeof VIEWS)[number];

/** The view after `view`. */
export const nextView = (view: View): View => VIEWS[(VIEWS.indexOf(view) + 1) % VIEWS.length]!;

const BAR_WIDTH_CELLS = 20;

/** A bar `BAR_WIDTH_CELLS` cells wide filled to `part` of `whole`. */
export function bar(part: number, whole: number): string {
  const cells = whole > 0 ? Math.round((Math.min(part, whole) / whole) * BAR_WIDTH_CELLS) : 0;

  return "█".repeat(cells) + "░".repeat(BAR_WIDTH_CELLS - cells);
}

const byMs = <T extends Tally>(o: Partial<Record<string, T>>): [string, T][] => Object.entries(o).flatMap(([k, t]): [string, T][] => (t ? [[k, t]] : [])).sort(([a, x], [b, y]) => y.ms - x.ms || y.count - x.count || a.localeCompare(b));

const mean = (t: Tally) => (t.count > 0 ? t.ms / t.count : 0);

const section = (title: string) => bold(title);

/** One stat row: name, count, total time, share of `total` and mean. */
const tallyRow = (name: string, nameWidth: number, t: Tally, total: number) => `  ${name.slice(0, nameWidth).padEnd(nameWidth)} ${String(t.count).padStart(6)} ${duration(t.ms).padStart(8)} ${pct(t.ms, total).padStart(6)} ${duration(mean(t)).padStart(8)}`;

/** The dashboard as plain lines (colour aside): totals, where Claude's time went, then the top tools, Bash classes, checks, skills and slowest commands. */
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
}

export function dashboardLines(s: Summary, workspaces: number, commands: readonly CommandRow[], extra: DashboardExtra = {}): string[] {
  const active = activeMs(s);
  const checks = checkTotals(s);
  const lines: string[] = [];

  // a window can hold only waiting, such as a PR in review, which still shows as stage time
  if (s.turns === 0 && s.sessions === 0 && s.toolMs === 0 && checks.count === 0 && commands.length === 0 && !extra.stages?.length && !extra.reclaims?.length && !extra.denials?.length) {
    return [dim("no history yet: it fills as Claude and checks run")];
  }

  lines.push(section("Totals"));
  lines.push(`  ${workspaces} workspace${workspaces === 1 ? "" : "s"} · ${s.sessions} session start${s.sessions === 1 ? "" : "s"} · ${s.turns} turn${s.turns === 1 ? "" : "s"} · ${duration(s.turnMs)} in turns · ${checks.count} check run${checks.count === 1 ? "" : "s"} (${duration(checks.ms)})`);
  lines.push("");
  lines.push(section("Where Claude's time went"));

  for (const [name, ms] of [["model", s.modelMs], ["tools", s.toolMs], ["permission", s.permissionMs], ["question", s.questionMs], ["idle", s.idleMs]] as const) {
    lines.push(`  ${name.padEnd(11)} ${bar(ms, active)} ${pct(ms, active).padStart(6)} ${duration(ms).padStart(8)}`);
  }

  lines.push(dim(`  blocked on the user: permission + question = ${duration(s.blockedMs)} (${s.permissions} prompt${s.permissions === 1 ? "" : "s"}, ${s.questions} question${s.questions === 1 ? "" : "s"}); idle: turn over, waiting for more work`));

  if (s.awayMs > 0) lines.push(dim(`  away ${duration(s.awayMs)} (gaps over 30m, not counted)`));
  lines.push(dim(`  ${s.toolCalls} tool call${s.toolCalls === 1 ? "" : "s"}, ${s.turns ? (s.toolCalls / s.turns).toFixed(1) : "0"} per turn, most ${s.maxCallsPerTurn} in one turn`));

  if (s.tokens.calls) {
    lines.push("");
    lines.push(section("Tokens"));
    lines.push(...tokenLines(s));
  }

  const more = extraLines(s);

  if (more.length) {
    lines.push("");
    lines.push(section("Cost, compaction, subagents"));
    lines.push(...more);
  }

  const skillTokens = topSkillTokens(s).slice(0, 8);

  if (skillTokens.length) {
    lines.push("");
    lines.push(section("Top skills by tokens"));

    for (const [name, k] of skillTokens) lines.push(`  ${name.slice(0, 28).padEnd(28)} ${String(k.turns).padStart(4)} turns ${formatTokens(k.tokens).padStart(7)} tokens ${k.priced ? formatUsd(k.usd).padStart(8) : "     n/a"}`);
  }

  const tools = byMs(s.tools);
  const toolTotal = tools.reduce((n, [, t]) => n + t.ms, 0);

  lines.push("");
  lines.push(section("Time in each tool"));

  if (!tools.length) lines.push(dim("  none yet"));
  else lines.push(dim(`  ${"tool".padEnd(18)} ${"calls".padStart(6)} ${"time".padStart(8)} ${"share".padStart(6)} ${"mean".padStart(8)}`));

  for (const [name, t] of tools.slice(0, 10)) lines.push(tallyRow(name, 18, t, toolTotal));

  const bash = byMs(s.bash);

  if (bash.length) {
    lines.push("");
    lines.push(section("Bash by kind"));

    const bashTotal = bash.reduce((n, [, x]) => n + x.ms, 0);

    for (const [cls, t] of bash) lines.push(tallyRow(cls, 18, t, bashTotal));
  }

  const groups = topGroups(s.groups);

  if (groups.length) {
    lines.push("");
    lines.push(section("Checks"));

    for (const [name, g] of groups.slice(0, 6)) lines.push(`${tallyRow(name, 18, g, checks.ms)}${g.failed ? colorize(`  ${g.failed} failed`, "red") : ""}${g.queuedMs > 0 ? dim(`  queued ${duration(g.queuedMs)}`) : ""}`);
  }

  const skills = byMs(s.skills);

  if (skills.length) {
    lines.push("");
    lines.push(section("Skills"));

    for (const [name, t] of skills.sort(([, a], [, b]) => b.count - a.count).slice(0, 8)) lines.push(`  ${name.slice(0, 32).padEnd(32)} ${String(t.count).padStart(4)}×`);
  }

  if (extra.stages?.length) {
    lines.push("");
    lines.push(section("Time per stage"));
    lines.push(dim(`  ${"stage".padEnd(13)} ${"in".padStart(4)}      ${"wall".padStart(7)} ${"share".padStart(5)}  turns, turn time, tokens, cost, checks, waiting on others`));

    for (const l of stageTableLines(extra.stages)) {
      lines.push(`  ${l}`);
    }
  }

  if (extra.reclaims?.length) {
    lines.push("");
    lines.push(section("Reclaimed (a workspace held most of the machine; its builds were stopped)"));

    for (const l of reclaimLines(extra.reclaims).slice(0, 12)) lines.push(`  ${l}`);
  }

  if (extra.denials?.length) {
    lines.push("");
    lines.push(section("Tool denials (the denials view has every case)"));

    for (const l of denialTableLines(extra.denials).slice(0, 8)) lines.push(`  ${l}`);
  }

  if (extra.prs?.length) {
    lines.push("");
    lines.push(section("Pull requests"));

    for (const l of prLines(extra.prs).slice(0, 12)) lines.push(`  ${l}`);
  }

  if (extra.cycles?.length) {
    lines.push("");
    lines.push(section("Cycle time per item"));

    for (const l of cycleLines(extra.cycles).slice(0, 12)) lines.push(`  ${l}`);
  }

  const pressure = extra.pressure ? pressureLines(extra.pressure) : [];

  if (pressure.length) {
    lines.push("");
    lines.push(section("Check queue pressure"));

    for (const l of pressure) lines.push(`  ${l}`);
  }

  if (extra.idle?.length) {
    lines.push("");
    lines.push(section(`Idle claims (no turn in ${extra.idleDays ?? 7}+ days): icebox candidates`));

    for (const w of extra.idle.slice(0, 12)) lines.push(`  ${w.ws.slice(0, 28).padEnd(28)} idle ${w.idleDays}d${w.lastTurnAt === undefined ? " (never had a turn)" : ""}`);
  }

  if (commands.length) {
    lines.push("");
    lines.push(section("Slowest commands (by worst run)"));

    for (const c of [...commands].sort((a, b) => b.maxMs - a.maxMs).slice(0, 5)) lines.push(`  ${c.label.slice(0, 28).padEnd(28)} ${c.source.padEnd(5)} ${c.cls.padEnd(9)} worst ${duration(c.maxMs).padStart(7)}  ${c.count}×`);
  }

  return lines;
}

/** The dashboard's `lines` as screen rows, scrolled by `offset`. */
export function renderDashboard(lines: readonly string[], offset: number, height: number, width: number, windowLabel: string, message = ""): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - DASHBOARD_CHROME);
  const rows: string[] = [boxTop(`Stats dashboard · ${windowLabel}`, width)];

  for (let i = 0; i < body; i++) rows.push(boxRow(fit(lines[offset + i] ?? "", inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfDashboard, { [Action.Down]: "scroll", [Action.Refresh]: "reload" })}   w window`, inner))));
  rows.push(boxBottom(width, `${lines.length} lines`));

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

/** The commands view's columns: what the header cells are and how each sorts. */
export const COMMAND_COLUMNS: readonly Column<CommandRow>[] = [
  { id: "command", label: "command", kind: ColumnKind.String, value: (r) => r.label },
  { id: "from", label: "from", kind: ColumnKind.String, value: (r) => r.source },
  { id: "kind", label: "kind", kind: ColumnKind.String, value: (r) => r.cls },
  { id: "runs", label: "runs", kind: ColumnKind.Count, value: (r) => r.count },
  { id: "total", label: "total", kind: ColumnKind.Duration, value: (r) => r.ms },
  { id: "mean", label: "mean", kind: ColumnKind.Duration, value: meanMs },
  { id: "worst", label: "worst", kind: ColumnKind.Duration, value: (r) => r.maxMs },
  { id: "fail", label: "fail", kind: ColumnKind.Count, value: (r) => r.failed },
];

/** The columns `s` steps through, in order. */
export const COMMAND_PRESETS: readonly string[] = ["total", "runs", "worst", "mean"];

/** The sort the view starts in: the most total time first. */
export const COMMAND_DEFAULT: SortState = { column: "total", desc: true };

export const nextOf = <T>(all: readonly T[], v: T): T => all[(all.indexOf(v) + 1) % all.length]!;

/** The rows to list: only `source`, ordered by `sort`. Equal rows keep the default order: most total time, then label. */
export function listCommands(rows: readonly CommandRow[], source: CommandSource, sort: SortState | undefined = COMMAND_DEFAULT): CommandRow[] {
  const base = rows.filter((r) => source === "all" || r.source === source).sort((a, b) => b.ms - a.ms || a.label.localeCompare(b.label));

  return sortRows(base, COMMAND_COLUMNS, sort);
}

/** The tool denials view as screen rows: one row per case; the selected row's reason, tools and workspaces show below. */
export function renderDenials(list: readonly DenialRow[], selected: number, offset: number, height: number, width: number, windowLabel: string, sort: SortState | undefined, message = "", now = Date.now()): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - VIEW_CHROME);
  const state = sort;
  const mark = (label: string, padded: string, id: string) => markCell(padded, label, state, id);
  const header = `${mark("from", "from".padEnd(10), "from")} ${mark("rule", "rule".padEnd(56), "rule")} ${mark("count", "count".padStart(6), "count")}  ${mark("ws", "ws".padStart(6), "ws")}  ${markCell("last seen", "last seen", state, "last", true)}`;
  const rows: string[] = [boxTop(`Tool denials · ${windowLabel} · ${sortTitle(state, DENIAL_COLUMNS) || "default order"}`, width), boxRow(dim(fit(header, inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, line] of denialTableLines(visible, now).entries()) {
    const text = fit(line, inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit("no denials: the guard, the permission classifier and your rejections are recorded as they happen", inner)) : fit("", inner)));
  const d = list[selected];
  const total = list.reduce((n, r) => n + r.count, 0);

  rows.push(boxRow(fit(d ? `why     ${d.reason}` : "", inner)));
  rows.push(boxRow(fit(d ? `what    ${d.tools.join(", ")}${d.commandClasses.length ? ` (${d.commandClasses.join(", ")})` : ""}, ${percent(d.count, total)}% of the listed denials, first seen ${ago(now - d.firstAt)} ago` : "", inner)));
  rows.push(boxRow(fit(d ? `in      ${d.workspaces.join(", ")}` : "", inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfDenials, { [Action.Sort]: "order", [Action.Refresh]: "reload" })}   w window`, inner))));
  rows.push(boxBottom(width, `${list.length} case${list.length === 1 ? "" : "s"}, ${total} denial${total === 1 ? "" : "s"}`));

  return rows;
}

/** The commands view as screen rows; the selected row's whole command (check runs only) and queue wait show below. */
export function renderCommands(list: readonly CommandRow[], selected: number, offset: number, height: number, width: number, windowLabel: string, source: CommandSource, sort: SortState | undefined, message = "", filter: { note: string; total: number } = { note: "", total: list.length }): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - VIEW_CHROME);
  const state = sort;
  const mark = (label: string, padded: string, id: string) => markCell(padded, label, state, id);
  const header = `${mark("command", "command".padEnd(28), "command")} ${mark("from", "from".padEnd(5), "from")} ${mark("kind", "kind".padEnd(9), "kind")} ${mark("runs", "runs".padStart(5), "runs")} ${mark("total", "total".padStart(8), "total")} ${mark("mean", "mean".padStart(8), "mean")} ${mark("worst", "worst".padStart(8), "worst")} ${mark("fail", "fail".padStart(4), "fail")}`;
  const rows: string[] = [boxTop(`Commands · ${windowLabel} · ${source} · ${sortTitle(state, COMMAND_COLUMNS) || "default order"}${filter.note ? ` · ${filter.note} · ${list.length} of ${filter.total}` : ""}`, width), boxRow(dim(fit(header, inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, c] of visible.entries()) {
    const line = `${c.label.slice(0, 28).padEnd(28)} ${c.source.padEnd(5)} ${c.cls.padEnd(9)} ${String(c.count).padStart(5)} ${duration(c.ms).padStart(8)} ${duration(c.count ? c.ms / c.count : 0).padStart(8)} ${duration(c.maxMs).padStart(8)} ${String(c.failed).padStart(4)}`;
    const text = fit(line, inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit(filter.note ? `no commands match ${filter.note}` : "no commands yet: they fill as Claude runs Bash and `overbridge check` runs", inner)) : fit("", inner)));
  const c = list[selected];
  const total = list.reduce((n, r) => n + r.ms, 0);

  rows.push(boxRow(fit(c ? `what    ${c.source === "bash" ? "Claude Bash call" : "overbridge check run"}, kind ${c.cls}, ${percent(c.ms, total)}% of the listed time${c.queuedMs > 0 ? `, queued ${duration(c.queuedMs)}` : ""}` : "", inner)));
  rows.push(boxRow(fit(c ? (c.fulls.length ? `full    ${c.fulls.join("   ")}` : c.source === "bash" ? "full    not kept: Bash history stores only the leading words" : "") : "", inner)));
  rows.push(boxRow(fit(c && c.failed > 0 ? colorize(`failed  ${c.failed} of ${c.count} runs`, "red") : "", inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfCommands, { [Action.Source]: "from", [Action.Sort]: "order", [Action.Refresh]: "reload" })}   t threshold   w window`, inner))));
  rows.push(boxBottom(width, `${list.length} command${list.length === 1 ? "" : "s"}`));

  return rows;
}
