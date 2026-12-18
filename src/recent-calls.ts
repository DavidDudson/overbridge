import { contextByCall } from "./call-stats";
import type { ContextCall } from "./context-track";
import { addedText } from "./context-stats";
import type { ClaudeRecord, HistoryRecord, HistoryStore } from "./history";
import { formatDuration } from "./check-estimate";
import { Action, Keyset, legendOf } from "./keys";
import { type Column, ColumnKind, markCell, type SortState, sortTitle } from "./table-sort";
import { bold, boxBottom, type Color, boxRow, boxTop, cell, colorize, dim, fit, inverse, stripControl } from "./term";

/** The tools whose calls the recent-calls views list. */
export const CallTool = { Bash: "Bash", Repl: "REPL", All: "all" } as const;

export type CallTool = (typeof CallTool)[keyof typeof CallTool];

/** One tool call from a workspace's history: what it was (never its text), how it ended and how long it took. */
export interface RecentCall {
  ws: string;
  tool: string;
  /** Epoch ms the call started. */
  start: number;
  /** Epoch ms it ended; undefined while it has no `PostToolUse` yet. */
  end?: number;
  failed: boolean;
  cls?: string;
  label?: string;
  id: string;
  /** The turn (prompts seen so far in the read) it started in: what "the next call" is measured within. */
  turn: number;
  /** A Bash call's normalised pattern, when the hook recorded one. */
  pattern?: string;
  /** What it returned, in characters (stdout, stderr), when recorded. */
  out?: number;
  err?: number;
  /** The failure class, on a failed call. */
  fail?: string;
  /** Where it sat in the context, when its turn's transcript was read. */
  ctx?: ContextCall;
}

/** How long the recent-calls views look back. */
export const CALLS_WINDOW_MS = 60 * 60_000;

/** At most this many calls, newest first. */
const CALLS_LIMIT = 500;

/** A call with no end this long after it started was interrupted, not running. */
export const CALL_OPEN_MAX_MS = 10 * 60_000;

/** Identifies a call across re-reads, so the cursor can stay on it. */
export const callKey = (c: RecentCall) => `${c.ws}@${c.id}`;

/** Every call of `tool` (any tool for `CallTool.All`) in `store` that started at or after `sinceMs`, newest first, at most `limit`. A call still open shows only when young. */
export function recentCalls(store: HistoryStore, tool: CallTool, sinceMs: number, now: number, limit = CALLS_LIMIT): RecentCall[] {
  const calls = store.workspaces().flatMap((ws) => callsOfWorkspace(ws, store.read(ws, sinceMs), tool, now));

  return calls.toSorted((a, b) => b.start - a.start).slice(0, limit);
}

const startedCall = (ws: string, r: ClaudeRecord & { tool: string; id: string }, turn: number): RecentCall => {
  const call: RecentCall = { ws, tool: r.tool, start: r.at, failed: false, id: r.id, turn };

  if (r.cls) call.cls = r.cls;

  if (r.pattern) call.pattern = r.pattern;

  if (r.label) call.label = r.label;

  return call;
};

const finishedCall = (call: RecentCall, r: ClaudeRecord, ctx: ContextCall | undefined): RecentCall => {
  const done: RecentCall = { ...call, end: r.at, failed: r.event === "PostToolUseFailure" };

  if (r.out !== undefined) done.out = r.out;

  if (r.err !== undefined) done.err = r.err;

  if (r.fail) done.fail = r.fail;

  if (ctx) done.ctx = ctx;

  return done;
};

/** Moves the open call `r` ended from `open` to `calls`; a call never seen to start is ignored. */
function finish(open: Map<string, RecentCall>, r: ClaudeRecord & { id: string }, contexts: ReadonlyMap<string, ContextCall>, calls: RecentCall[]) {
  const call = open.get(r.id);

  if (!call) return;
  open.delete(r.id);
  calls.push(finishedCall(call, r, contexts.get(r.id)));
}

/** One workspace's calls: each finished one, and each still open one that is young. */
function callsOfWorkspace(ws: string, records: readonly HistoryRecord[], tool: CallTool, now: number): RecentCall[] {
  const calls: RecentCall[] = [];
  const open = new Map<string, RecentCall>();
  const contexts = contextByCall(records);
  let turn = 0;

  for (const r of records) {
    if (r.kind !== "claude") continue;

    // a turn that ended or began leaves no call running: one still open was blocked or interrupted
    if (r.event === "Stop" || r.event === "UserPromptSubmit") {
      if (r.event === "UserPromptSubmit") turn++;
      open.clear();

      continue;
    }

    if (!r.tool || (tool !== CallTool.All && r.tool !== tool) || !r.id) continue;

    if (r.event === "PreToolUse") open.set(r.id, startedCall(ws, { ...r, tool: r.tool, id: r.id }, turn));
    else if (r.event === "PostToolUse" || r.event === "PostToolUseFailure") finish(open, { ...r, id: r.id }, contexts, calls);
  }

  for (const call of open.values()) {
    if (now - call.start < CALL_OPEN_MAX_MS) calls.push(call);
  }

  return calls;
}

export interface CallsView {
  /** The window's label for the title, "1h" when absent. */
  windowLabel?: string;
  /** The active filter's words ("slow > 1m"); empty or absent for none. */
  filterNote?: string;
  /** Calls read before the filter, to show "shown of total". */
  total?: number;
  selected: number;
  offset: number;
  height: number;
  width: number;
  message: string;
  now: number;
  /** The sort in force, for the header marker; none shows newest first. */
  sort?: SortState;
}

/** Rows the frame takes beyond the list: top border, header, footer, bottom border. */
export const CALLS_CHROME = 4;

const LEGEND = `${legendOf(Keyset.checksRecent, { [Action.Down]: "select" })}   t threshold   w window`;
const AGO_COLUMNS = 10;
const WS_COLUMNS = 24;
const RESULT_COLUMNS = 10;
const TIME_COLUMNS = 7;
const CLASS_COLUMNS = 9;
const CTX_COLUMNS = 7;
const TOOL_COLUMNS = 12;

const resultOf = (c: RecentCall) => (c.end === undefined ? "▶ running" : c.failed ? "✗ failed" : "✓ ok");

const colorOf = (c: RecentCall): Color => (c.end === undefined ? "blue" : c.failed ? "red" : "green");

const tookMs = (c: RecentCall) => (c.end === undefined ? undefined : c.end - c.start);

/** The calls views' columns (`tool` only where every tool is listed). `started` sorts by time, so its first press lists the newest first. */
export const callColumns = (all: boolean): readonly Column<RecentCall>[] => [
  { id: "started", label: "started", kind: ColumnKind.Duration, startsAsc: true, value: (c) => -c.start },
  { id: "workspace", label: "workspace", kind: ColumnKind.String, value: (c) => c.ws },
  ...(all ? [{ id: "tool", label: "tool", kind: ColumnKind.String, value: (c: RecentCall) => c.tool }] : []),
  { id: "result", label: "result", kind: ColumnKind.String, value: resultOf },
  { id: "took", label: "took", kind: ColumnKind.Duration, value: tookMs },
  { id: "context", label: "context", kind: ColumnKind.Number, value: (c) => c.ctx?.added },
  { id: "class", label: "class", kind: ColumnKind.String, value: (c) => c.cls },
  { id: "what", label: "what", kind: ColumnKind.String, value: (c) => c.label ?? c.tool },
];

const callText = (c: RecentCall, now: number, all: boolean) =>
  [
    cell(`${formatDuration(now - c.start)} ago`, AGO_COLUMNS),
    cell(c.ws.slice(0, WS_COLUMNS), WS_COLUMNS),
    ...(all ? [cell(stripControl(c.tool).slice(0, TOOL_COLUMNS), TOOL_COLUMNS)] : []),
    cell(resultOf(c), RESULT_COLUMNS),
    cell(c.end === undefined ? "-" : formatDuration(c.end - c.start), TIME_COLUMNS),
    cell(addedText(c.ctx).padStart(CTX_COLUMNS), CTX_COLUMNS),
    cell(c.cls ?? "", CLASS_COLUMNS),
    stripControl(c.label ?? c.tool),
  ].join(" ");

/** Totals for the bottom border: calls, failures and the time they took. */
export function callTotals(rows: readonly RecentCall[]): string {
  const failed = rows.filter((c) => c.failed).length;
  const ms = rows.reduce((sum, c) => sum + (c.end === undefined ? 0 : c.end - c.start), 0);

  return `${rows.length} calls · ${failed} failed · took ${formatDuration(ms)}`;
}

/** The recent calls view as screen rows: newest first. Pure, so it is snapshot-tested. */
export function renderCalls(rows: readonly RecentCall[], tool: CallTool, { selected, offset, height, width, message, now, windowLabel = "1h", filterNote = "", total = rows.length, sort }: CallsView): string[] {
  const inner = width - 4;
  const all = tool === CallTool.All;
  const noun = all ? "tool" : tool;
  const body = Math.max(1, height - CALLS_CHROME);
  const m = (label: string, width: number, id: string) => markCell(cell(label, width), label, sort, id);
  const head = [m("started", AGO_COLUMNS, "started"), m("workspace", WS_COLUMNS, "workspace"), ...(all ? [m("tool", TOOL_COLUMNS, "tool")] : []), m("result", RESULT_COLUMNS, "result"), m("took", TIME_COLUMNS, "took"), markCell("context".padStart(CTX_COLUMNS), "context", sort, "context"), m("class", CLASS_COLUMNS, "class"), markCell("what", "what", sort, "what", true)].join(" ");
  const visible = rows.slice(offset, offset + body);

  const lines = visible.map((c, i) => {
    const text = fit(callText(c, now, all), inner);

    return boxRow(offset + i === selected ? inverse(text) : colorize(text, colorOf(c)));
  });

  const empty = filterNote ? `no ${noun} calls match ${filterNote}` : `no ${noun} calls in this window`;
  const padding = Array.from({ length: body - visible.length }, (_, i) => boxRow(rows.length === 0 && i === 0 ? dim(fit(empty, inner)) : fit("", inner)));
  const footer = message.startsWith("error: ") ? colorize(fit(message, inner), "red") : message ? bold(fit(message, inner)) : dim(fit(LEGEND, inner));

  return [boxTop(`Recent ${noun} calls (${windowLabel})${filterNote ? ` · ${filterNote} · ${rows.length} of ${total}` : ""}${sort ? ` · ${sortTitle(sort, callColumns(all))}` : ""}`, width), boxRow(dim(fit(head, inner))), ...lines, ...padding, boxRow(footer), boxBottom(width, callTotals(rows), "blue")];
}
