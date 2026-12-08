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

/** The view as screen rows; the selected row's workspaces, build and stack show below. */
export function renderErrors(list: readonly ErrorRow[], selected: number, offset: number, height: number, width: number, windowLabel: string, sort: SortState | undefined, message = "", now = Date.now()): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - CHROME);
  const mark = (label: string, padded: string, id: string, right = false) => markCell(padded, label, sort, id, right);
  const header = `${mark("component", "component".padEnd(16), "component")} ${mark("count", "count".padStart(7), "count", true)} ${mark("ws", "ws".padStart(6), "ws", true)}  ${mark("last seen", "last seen".padEnd(8), "last")}  ${mark("message", "message", "message")}`;
  const rows: string[] = [boxTop(`Internal errors · ${windowLabel} · ${sortTitle(sort, ERROR_COLUMNS) || "default order"}`, width), boxRow(dim(fit(header, inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, r] of visible.entries()) {
    const text = fit(errorLine(r, now), inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit("no internal errors recorded: the engine reports what it catches and what crashes", inner)) : fit("", inner)));
  const r = list[selected];
  const total = list.reduce((n, e) => n + e.count, 0);

  rows.push(boxRow(fit(r ? `seen    first ${ago(now - r.firstAt)} ago, last ${ago(now - r.lastAt)} ago${r.fatal ? ", took a process down" : ""}; build ${r.build ?? "?"}` : "", inner)));
  rows.push(boxRow(fit(r ? `in      ${r.workspaces.length ? r.workspaces.join(", ") : "no workspace named"}${r.op?.cmd ? `; failed op ${r.op.argv ?? r.op.cmd}${r.op.exit === undefined ? "" : ` exit ${r.op.exit}`}${r.op.timeout ? " (timeout)" : ""}` : ""}` : "", inner)));
  rows.push(boxRow(fit(r ? `stack   ${(r.stack ?? "none recorded").split("\n").slice(1, 3).map((l) => l.trim()).join(" | ") || r.frame || "none recorded"}` : "", inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfErrors, { [Action.Sort]: "order", [Action.Refresh]: "reload" })}   w window; overbridge logs tail for the lines`, inner))));
  rows.push(boxBottom(width, `${list.length} cause${list.length === 1 ? "" : "s"}, ${total} error${total === 1 ? "" : "s"}`));

  return rows;
}
