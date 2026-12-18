import { type HookRow, type MissingPre, type Offender, hookRecords, hookRows, missingPre, msText, sumMissing, worstOffenders } from "./hook-stats";
import { historyStore, type HistoryStore } from "./history";
import { hookTimingStore } from "./hook-timing";
import { Action, Keyset, legendOf } from "./keys";
import { VIEW_CHROME } from "./perf-views";
import { type Column, ColumnKind, markCell, type SortState, sortRows, sortTitle } from "./table-sort";
import { bold, boxBottom, boxRow, boxTop, dim, fit, inverse } from "./term";

/**
 * The Stats tab's hooks view: how long each overbridge hook process takes, per hook and event (`src/hook-stats.ts` folds the
 * records, `overbridge history --by hooks` prints the same). Read straight from the hook timing files and the history of the
 * window, so it needs no field in `perf.json`.
 */


/** The hooks view's columns: what the header cells are and how each sorts. */
export const HOOK_COLUMNS: readonly Column<HookRow>[] = [
  { id: "hook", label: "hook", kind: ColumnKind.String, value: (r) => r.hook },
  { id: "event", label: "event", kind: ColumnKind.String, value: (r) => r.event },
  { id: "impl", label: "impl", kind: ColumnKind.String, value: (r) => r.impl },
  { id: "runs", label: "runs", kind: ColumnKind.Count, value: (r) => r.runs },
  { id: "p50", label: "p50", kind: ColumnKind.Duration, value: (r) => r.p50 },
  { id: "p95", label: "p95", kind: ColumnKind.Duration, value: (r) => r.p95 },
  { id: "max", label: "max", kind: ColumnKind.Duration, value: (r) => r.max },
  { id: "boot", label: "boot p95", kind: ColumnKind.Duration, value: (r) => r.bootP95 },
  { id: "block", label: "block", kind: ColumnKind.Count, value: (r) => r.blocked },
  { id: "error", label: "error", kind: ColumnKind.Count, value: (r) => r.errors },
];

/** The columns `s` steps through, in order. */
export const HOOK_PRESETS: readonly string[] = ["p95", "max", "runs", "boot"];

/** The sort the view starts in: the slowest p95 first. */
export const HOOK_DEFAULT: SortState = { column: "p95", desc: true };

/** The rows ordered by `sort`; equal rows keep the slowest-first order of `hookRows`. */
export const listHooks = (rows: readonly HookRow[], sort: SortState | undefined = HOOK_DEFAULT): HookRow[] => sortRows([...rows], HOOK_COLUMNS, sort);

/** The rows the view reserves around the hook list: the shared view chrome. */
export const HOOKS_CHROME = VIEW_CHROME;

/** What the view shows for a window. */
export interface HookView {
  rows: readonly HookRow[];
  offenders: readonly Offender[];
  missing: MissingPre;
}

const OFFENDERS = 5;

/** The view for the window that starts at `sinceMs` (0 for all). */
export function hookView(sinceMs: number, timing: HistoryStore = hookTimingStore(), history: HistoryStore = historyStore()) : HookView {
  const records = timing.workspaces().flatMap((ws) => hookRecords(ws, timing.read(ws, sinceMs)));

  const view: HookView = {
    rows: hookRows(records),
    offenders: worstOffenders(records, OFFENDERS),
    missing: sumMissing(history.workspaces().map((ws) => missingPre(history.read(ws, sinceMs), sinceMs))),
  };

  return view;
}

const line = (r: HookRow) => `${r.hook.padEnd(10)} ${(r.event || "?").padEnd(18)} ${r.impl.padEnd(4)} ${String(r.runs).padStart(6)} ${msText(r.p50).padStart(7)} ${msText(r.p95).padStart(7)} ${msText(r.max).padStart(7)} ${msText(r.bootP95).padStart(9)} ${String(r.blocked).padStart(6)} ${String(r.errors).padStart(6)}`;

/** Where the hooks view sits on screen and how it is sorted. */
export interface HooksFrame {
  selected: number;
  offset: number;
  height: number;
  width: number;
  windowLabel: string;
  sort: SortState | undefined;
  chrome: number;
  message?: string;
}

const eventOf = (r: { event: string }) => r.event || "?";

/** The three detail lines below the list: the selected row's dominant stage, the slowest run, and the calls with no recorded start. */
function detailTexts(view: HookView, r: HookRow | undefined): string[] {
  const worst = view.offenders[0];
  const stage = r ? `stage   the slowest ${r.hook} ${eventOf(r)} run spent most of its time in ${r.worstStage}` : "";
  const slowest = worst ? `slowest ${msText(worst.ms)} ${worst.hook} ${worst.impl} ${eventOf(worst)}${worst.tool ? ` ${worst.tool}` : ""} in ${worst.ws}: ${worst.stage} ${msText(worst.stageMs)}` : "";
  const missing = view.missing.calls ? `no PreToolUse recorded for ${view.missing.missing} of ${view.missing.calls} tool calls (a hook killed at its timeout, or one that never started)` : "";

  return [stage, slowest, missing];
}

function headerLine(sort: SortState | undefined): string {
  const mark = (label: string, padded: string, id: string, right = false) => markCell(padded, label, sort, id, right);

  return `${mark("hook", "hook".padEnd(10), "hook")} ${mark("event", "event".padEnd(18), "event")} ${mark("impl", "impl".padEnd(4), "impl")} ${mark("runs", "runs".padStart(6), "runs")} ${mark("p50", "p50".padStart(7), "p50")} ${mark("p95", "p95".padStart(7), "p95")} ${mark("max", "max".padStart(7), "max")} ${mark("boot p95", "boot p95".padStart(9), "boot")} ${mark("block", "block".padStart(6), "block")} ${mark("error", "error".padStart(6), "error")}`;
}

/** The hooks view as screen rows; the selected row's dominant stage, the slowest runs and the calls with no recorded start show below. */
export function renderHooks(view: HookView, list: readonly HookRow[], frame: HooksFrame): string[] {
  const { selected, offset, height, width, windowLabel, sort, chrome, message = "" } = frame;
  const inner = width - 4;
  const body = Math.max(1, height - chrome);
  const rows: string[] = [boxTop(`Hook latency · ${windowLabel} · ${sortTitle(sort, HOOK_COLUMNS) || "default order"}`, width), boxRow(dim(fit(headerLine(sort), inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, r] of visible.entries()) {
    const text = fit(line(r), inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit("no hook runs yet: every guard, hook and agent-gate run is timed as the agent makes tool calls", inner)) : fit("", inner)));

  rows.push(...detailTexts(view, list[selected]).map((t) => boxRow(fit(t, inner))));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfHooks, { [Action.Sort]: "order", [Action.Refresh]: "reload" })}   w window`, inner))));
  rows.push(boxBottom(width, `${list.length} hook event${list.length === 1 ? "" : "s"}, ${list.reduce((n, x) => n + x.runs, 0)} runs`));

  return rows;
}
