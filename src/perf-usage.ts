import { Action, Keyset, legendOf } from "./keys";
import { ago, duration, pct } from "./history-report";
import { formatCpu, formatKb } from "./proc-usage";
import { type Column, ColumnKind, markCell, type SortState, sortRows, sortTitle } from "./table-sort";
import { bold, boxBottom, boxRow, boxTop, dim, fit, inverse } from "./term";
import { hasLimits, type LimitsView, type MachineView, type UsageRow } from "./usage-stats";
import { LIMIT_WINDOW_SECS, LIMIT_WINDOWS, type LimitStats, type LimitWindow, type Stat } from "./usage-series";
import { hoursFor, leftText, timeLeft } from "./limits";
import { type WorkingHours, workingTimeText } from "./working-hours";

const spanText = (secs: number, hours: WorkingHours | undefined): string => (hours ? `${workingTimeText(secs)} working` : timeLeft(secs));

/**
 * The Stats tab's usage view (a top-style table: every workspace's memory and CPU now, on average and at the most over the
 * window) and machine view (the whole machine's CPU, memory, load and stalls as sparklines and numbers).
 */

/** Rows a view's frame uses besides its body (borders, header, three detail rows and the legend). */
const CHROME = 7;

/** The usage view's columns: what the header cells are and how each sorts. */
export const USAGE_COLUMNS: readonly Column<UsageRow>[] = [
  { id: "ws", label: "workspace", kind: ColumnKind.String, value: (r) => r.ws },
  { id: "mem", label: "mem", kind: ColumnKind.Number, value: (r) => r.lastMemKb },
  { id: "memavg", label: "avg", kind: ColumnKind.Number, value: (r) => r.memKb.avg },
  { id: "memp95", label: "p95", kind: ColumnKind.Number, value: (r) => r.memKb.p95 },
  { id: "memmax", label: "max", kind: ColumnKind.Number, value: (r) => r.memKb.max },
  { id: "cpu", label: "cpu", kind: ColumnKind.Number, value: (r) => r.lastCpu },
  { id: "cpuavg", label: "avg", kind: ColumnKind.Number, value: (r) => r.cpu.avg },
  { id: "cpumax", label: "max", kind: ColumnKind.Number, value: (r) => r.cpu.max },
  { id: "procs", label: "procs", kind: ColumnKind.Count, value: (r) => r.lastProcs },
];

/** The columns `s` steps through, in order. */
export const USAGE_PRESETS: readonly string[] = ["mem", "cpu", "memavg", "memmax", "cpuavg", "ws"];

/** The sort the view starts in: most memory now first, as `top` does. */
export const USAGE_DEFAULT: SortState = { column: "mem", desc: true };

/** The rows ordered by `sort`; equal rows keep the order they come in (most memory now, then name). */
export const listUsage = (rows: readonly UsageRow[], sort: SortState | undefined = USAGE_DEFAULT): UsageRow[] => sortRows(rows, USAGE_COLUMNS, sort);

const mem = (kb: number) => formatKb(kb).padStart(6);
const cpuCell = (p: number) => formatCpu(p).padStart(5);

/** One table row: the workspace, then memory now / avg / p95 / max, CPU now / avg / max, and processes now. */
function usageLine(r: UsageRow): string {
  return `${r.ws.slice(0, 26).padEnd(26)} ${mem(r.lastMemKb)} ${mem(r.memKb.avg)} ${mem(r.memKb.p95)} ${mem(r.memKb.max)}  ${cpuCell(r.lastCpu)} ${cpuCell(r.cpu.avg)} ${cpuCell(r.cpu.max)}  ${String(r.lastProcs).padStart(5)}`;
}

/** Where the usage view sits on screen and what it shows besides the rows. */
interface UsageFrame {
  selected: number;
  offset: number;
  height: number;
  width: number;
  windowLabel: string;
  windowMs: number | undefined;
  sort: SortState | undefined;
  message?: string;
  now?: number;
  limits?: LimitsView;
}

/** The usage view as screen rows; the selected row's coverage and p95 show below. */
export function renderUsage(list: readonly UsageRow[], frame: UsageFrame): string[] {
  const { selected, offset, height, width, windowLabel, windowMs, sort, message = "", now = Date.now(), limits } = frame;
  const inner = width - 4;
  const body = Math.max(1, height - CHROME);
  const mark = (label: string, padded: string, id: string, right = false) => markCell(padded, label, sort, id, right);
  const header = `${mark("workspace", "workspace".padEnd(26), "ws")} ${mark("mem", "mem".padStart(6), "mem", true)} ${mark("avg", "avg".padStart(6), "memavg", true)} ${mark("p95", "p95".padStart(6), "memp95", true)} ${mark("max", "max".padStart(6), "memmax", true)}  ${mark("cpu", "cpu".padStart(5), "cpu", true)} ${mark("avg", "avg".padStart(5), "cpuavg", true)} ${mark("max", "max".padStart(5), "cpumax", true)}  ${mark("procs", "procs".padStart(5), "procs", true)}`;
  const rows: string[] = [boxTop(`Usage · ${windowLabel} · ${sortTitle(sort, USAGE_COLUMNS) || "default order"}`, width), boxRow(dim(fit(header, inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, r] of visible.entries()) {
    const text = fit(usageLine(r), inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit("no samples yet: the server records every perf.usage-interval-seconds", inner)) : fit("", inner)));
  const r = list[selected];

  rows.push(boxRow(fit(r ? `memory  p95 ${formatKb(r.memKb.p95)}, max ${formatKb(r.memKb.max)}; CPU p95 ${formatCpu(r.cpu.p95)}, max ${formatCpu(r.cpu.max)}; up to ${r.procsMax} processes` : "", inner)));
  rows.push(boxRow(fit(r ? `seen    ${r.samples} samples covering ${duration(r.coveredMs)} ${windowMs === undefined ? "" : `(${pct(r.coveredMs, windowMs)} of the window) `}, last ${ago(now - r.lastAt)} ago` : "", inner)));
  rows.push(boxRow(fit(limitSummary(limits), inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfUsage, { [Action.Sort]: "order", [Action.Refresh]: "reload" })}   w window`, inner))));
  rows.push(boxBottom(width, `${list.length} workspace${list.length === 1 ? "" : "s"}`));

  return rows;
}

const BLOCKS = "▁▂▃▄▅▆▇█";

/** `values` as at most `cells` values: each the mean of its group's samples, null when the group has none. */
function downsample(values: readonly (number | null)[], cells: number): (number | null)[] {
  if (values.length <= cells) return [...values];

  return Array.from({ length: cells }, (_, i) => {
    const group = values.slice(Math.floor((i * values.length) / cells), Math.floor(((i + 1) * values.length) / cells)).filter((v): v is number => v !== null);

    return group.length ? group.reduce((t, v) => t + v, 0) / group.length : null;
  });
}

/** A cell per value, scaled 0..`max`; a space where there was no sample. More values than `cells` are averaged in groups, so the row spans the whole window. */
export function sparkline(values: readonly (number | null)[], max: number, cells: number): string {
  return downsample(values, cells)
    .map((v) => (v === null ? " " : BLOCKS[Math.min(BLOCKS.length - 1, Math.max(0, Math.round((v / (max || 1)) * (BLOCKS.length - 1))))]!))
    .join("");
}

const statText = (s: Stat | undefined, f: (n: number) => string) => (s ? `avg ${f(s.avg).padStart(5)}  p95 ${f(s.p95).padStart(5)}  max ${f(s.max).padStart(5)}` : "no data".padEnd(28));
const percent = (n: number) => `${Math.round(n)}%`;
const load = (n: number) => n.toFixed(1);
const scaleOf = (values: readonly (number | null)[]) => Math.max(1, ...values.map((v) => v ?? 0));

/** What the machine views say with no sample. */
const NO_MACHINE_SAMPLES = "no machine samples yet: the server records every perf.usage-interval-seconds";

/** The machine summary as plain lines: one per measure with its numbers and a sparkline `cells` wide, then the time under pressure and coverage. */
function machineLines(view: MachineView, cells: number, now = Date.now(), limits?: LimitsView): string[] {
  const s = view.stats;
  const line = (name: string, text: string, series: readonly (number | null)[], max: number) => `${name.padEnd(7)} ${text}  ${sparkline(series, max, cells)}`;

  return [
    line("cpu", statText(s.cpu, percent), view.cpu, 100),
    line("memory", statText(s.memUsedPercent, percent), view.mem, 100),
    line("load", statText(s.load1, load), view.load, scaleOf(view.load)),
    line("stall", `mem PSI max ${percent(Math.max(0, ...view.stall.map((v) => v ?? 0)))}`.padEnd(30), view.stall, scaleOf(view.stall)),
    "",
    `pressure ${duration(s.pressureMs)} under pressure (${pct(s.pressureMs, s.coveredMs)} of covered time)`,
    `swap     avg ${percent(s.swapUsedPercent.avg)}, max ${percent(s.swapUsedPercent.max)} used`,
    `memory   lowest available ${formatKb(s.memAvailMinKb)} of ${formatKb(s.last.memTotalKb)}`,
    `covered  ${duration(s.coveredMs)} (${s.samples} samples), last ${ago(now - s.last.at)} ago`,
    ...(hasLimits(limits) ? ["", ...limitLines(limits, cells, now)] : []),
  ];
}

const LIMIT_NAMES: Record<LimitWindow, string> = { fiveHour: "session", weekly: "weekly" };

/** "12%/h, 100% in 4h30m, before the reset": how one window is being used up. */
function burnText(s: LimitStats, hours: WorkingHours | undefined): string {
  if (s.burnPerHour === undefined) return s.hitsLimit ? "limit reached" : "burn unknown this early in the window";

  const reach = s.hoursToLimit === undefined ? "" : s.hoursToLimit === 0 ? ", limit reached" : `, limit in ${spanText(s.hoursToLimit * 3600, hours)}${s.hitsLimit ? " (before the reset)" : ""}`;

  return `burn ${s.burnPerHour.toFixed(1)}%/h, ${percent(s.projectedPct ?? s.last.pct)} at the reset${reach}`;
}

/** Claude's usage limits as plain lines: per window the percent used (average, p95, peak) with a sparkline, then where it stands, resets and burns. */
export function limitLines(view: LimitsView, cells: number, now = Date.now()): string[] {
  const out: string[] = [];

  for (const w of LIMIT_WINDOWS) {
    const s = view[w];

    if (!s) continue;

    const hours = hoursFor(w, view.workingHours);
    const reset = s.last.resetsAt * 1000 > now ? `resets in ${leftText(s.last.resetsAt, LIMIT_WINDOW_SECS[w], now / 1000, hours)}${hours ? " working" : ""}` : "reset since";

    out.push(`${LIMIT_NAMES[w].padEnd(7)} ${statText(s.pct, percent)}  ${sparkline(w === "fiveHour" ? view.fiveHourSeries : view.weeklySeries, 100, cells)}`);
    out.push(`        now ${percent(s.last.pct)} (${ago(now - s.last.at)} ago), ${reset}, ${burnText(s, hours)}; ${s.windows} window${s.windows === 1 ? "" : "s"}, ${s.samples} samples`);
  }

  return out;
}

/** One line for the usage view's detail row: each window's percent now, peak and burn. */
export function limitSummary(view: LimitsView | undefined): string {
  if (!hasLimits(view)) return "";

  const part = (w: LimitWindow) => {
    const s = view[w];
    const name = LIMIT_NAMES[w];

    return s ? `${name} ${percent(s.last.pct)} (peak ${percent(s.pct.max)}${s.burnPerHour === undefined ? "" : `, ${s.burnPerHour.toFixed(1)}%/h`})` : `${name} –`;
  };

  return `limits  ${LIMIT_WINDOWS.map(part).join("; ")}`;
}

/** Where the machine view sits on screen and what it shows besides the summary. */
interface MachineFrame {
  height: number;
  width: number;
  windowLabel: string;
  message?: string;
  now?: number;
  limits?: LimitsView;
}

/** The machine view as screen rows. */
export function renderMachine(view: MachineView | undefined, frame: MachineFrame): string[] {
  const { height, width, windowLabel, message = "", now = Date.now(), limits } = frame;
  const inner = width - 4;
  const body = Math.max(1, height - 4);
  const cells = Math.max(10, Math.min(60, inner - 46));
  const lines = view ? machineLines(view, cells, now, limits) : [dim(NO_MACHINE_SAMPLES), ...(hasLimits(limits) ? ["", ...limitLines(limits, cells, now)] : [])];
  const rows = [boxTop(`Machine · ${windowLabel}`, width)];

  for (let i = 0; i < body; i++) rows.push(boxRow(fit(lines[i] ?? "", inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfMachine, { [Action.Refresh]: "reload" })}   w window`, inner))));
  rows.push(boxBottom(width, "whole machine"));

  return rows;
}
