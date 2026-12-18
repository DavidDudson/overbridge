import type { ErrorRow } from "./engine-error-stats";
import { errorLine } from "./engine-error-stats";
import { ago } from "./history-report";
import { Action, Keyset, legendOf } from "./keys";
import { type Column, ColumnKind, markCell, type SortState, sortRows, sortTitle } from "./table-sort";
import { bold, boxBottom, boxRow, boxTop, dim, fit, inverse } from "./term";

/** The Stats tab's errors view: internal errors the engine caught or crashed on (`reportError`), one row per fingerprint. */

const CHROME = 8;

export const ERROR_COLUMNS: readonly Column<ErrorRow>[] = [
  { id: "component", label: "component", kind: ColumnKind.String, value: (r) => r.component },
  { id: "count", label: "count", kind: ColumnKind.Count, value: (r) => r.count },
  { id: "ws", label: "ws", kind: ColumnKind.Count, value: (r) => r.workspaces.length },
  { id: "last", label: "last seen", kind: ColumnKind.Duration, value: (r) => r.lastAt },
  { id: "first", label: "first seen", kind: ColumnKind.Duration, value: (r) => r.firstAt },
  { id: "message", label: "message", kind: ColumnKind.String, value: (r) => r.message },
];

/** The columns `s` steps through, in order. */
export const ERROR_PRESETS: readonly string[] = ["count", "last", "first", "component"];

/** The sort the view starts in: most frequent first. */
export const ERROR_DEFAULT: SortState = { column: "count", desc: true };

/** The rows ordered by `sort`; equal rows keep the fold's order (most occurrences, newest, fingerprint). */
export const listErrors = (rows: readonly ErrorRow[], sort: SortState | undefined = ERROR_DEFAULT): ErrorRow[] => sortRows(rows, ERROR_COLUMNS, sort);

/** Where and how the errors view is drawn. */
export interface ErrorsScreen {
  selected: number;
  offset: number;
  height: number;
  width: number;
  windowLabel: string;
  sort: SortState | undefined;
  message?: string;
  now?: number;
}

const headerLine = (sort: SortState | undefined): string => {
  const mark = (label: string, padded: string, id: string, right = false) => markCell(padded, label, sort, id, right);

  return `${mark("component", "component".padEnd(16), "component")} ${mark("count", "count".padStart(7), "count", true)} ${mark("ws", "ws".padStart(6), "ws", true)}  ${mark("last seen", "last seen".padEnd(8), "last")}  ${mark("message", "message", "message")}`;
};

/** The list rows, padded to `body` with the empty-state note when there is nothing. */
function listRows(list: readonly ErrorRow[], s: ErrorsScreen, body: number, now: number): string[] {
  const inner = s.width - 4;
  const visible = list.slice(s.offset, s.offset + body);

  const rows = visible.map((r, i) => {
    const text = fit(errorLine(r, now), inner);

    return boxRow(s.offset + i === s.selected ? inverse(text) : text);
  });

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit("no internal errors recorded: the engine reports what it catches and what crashes", inner)) : fit("", inner)));

  return rows;
}

const failedOp = (op: ErrorRow["op"]): string => (op?.cmd ? `; failed op ${op.argv ?? op.cmd}${op.exit === undefined ? "" : ` exit ${op.exit}`}${op.timeout ? " (timeout)" : ""}` : "");

/** The selected row's three detail lines: when, where and the stack; empty with no selection. */
function detailLines(r: ErrorRow | undefined, now: number): string[] {
  if (!r) return ["", "", ""];

  return [
    `seen    first ${ago(now - r.firstAt)} ago, last ${ago(now - r.lastAt)} ago${r.fatal ? ", took a process down" : ""}; build ${r.build ?? "?"}`,
    `in      ${r.workspaces.length ? r.workspaces.join(", ") : "no workspace named"}${failedOp(r.op)}`,
    `stack   ${(r.stack ?? "none recorded").split("\n").slice(1, 3).map((l) => l.trim()).join(" | ") || r.frame || "none recorded"}`,
  ];
}

const plural = (n: number, word: string): string => `${n} ${word}${n === 1 ? "" : "s"}`;

/** The view as screen rows; the selected row's workspaces, build and stack show below. */
export function renderErrors(list: readonly ErrorRow[], s: ErrorsScreen): string[] {
  const inner = s.width - 4;
  const now = s.now ?? Date.now();
  const message = s.message ?? "";
  const total = list.reduce((n, e) => n + e.count, 0);
  const hint = `${legendOf(Keyset.perfErrors, { [Action.Sort]: "order", [Action.Refresh]: "reload" })}   w window; overbridge logs tail for the lines`;

  return [
    boxTop(`Internal errors · ${s.windowLabel} · ${sortTitle(s.sort, ERROR_COLUMNS) || "default order"}`, s.width),
    boxRow(dim(fit(headerLine(s.sort), inner))),
    ...listRows(list, s, Math.max(1, s.height - CHROME), now),
    ...detailLines(list[s.selected], now).map((l) => boxRow(fit(l, inner))),
    boxRow(message ? bold(fit(message, inner)) : dim(fit(hint, inner))),
    boxBottom(s.width, `${plural(list.length, "cause")}, ${plural(total, "error")}`),
  ];
}
