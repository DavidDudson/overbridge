import type { ClaudeRecord, HistoryStore } from "./history";
import { formatDuration } from "./check-estimate";
import { Action, Keyset, legendOf } from "./keys";
import { bold, boxBottom, type Color, boxRow, boxTop, cell, colorize, dim, fit, inverse, stripControl } from "./term";

/** The tools whose calls the recent-calls views list. */
export const CallTool = { Bash: "Bash", Repl: "REPL", All: "all" } as const;

export type CallTool = (typeof CallTool)[keyof typeof CallTool];

/** One Bash or REPL call from a workspace's history: what it was (never its text), how it ended and how long it took. */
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
}

/** How long the recent-calls views look back. */
export const CALLS_WINDOW_MS = 60 * 60_000;

/** At most this many calls, newest first. */
export const CALLS_LIMIT = 500;

/** A call with no end this long after it started was interrupted, not running. */
export const CALL_OPEN_MAX_MS = 10 * 60_000;

/** Identifies a call across re-reads, so the cursor can stay on it. */
export const callKey = (c: RecentCall) => `${c.ws}@${c.id}`;

/** Every `tool` call in `store` that started at or after `sinceMs`, newest first, at most `limit`. A call still open shows only when young. */
export function recentCalls(store: HistoryStore, tool: CallTool, sinceMs: number, now: number, limit = CALLS_LIMIT): RecentCall[] {
  const calls: RecentCall[] = [];

  for (const ws of store.workspaces()) {
    const open = new Map<string, RecentCall>();

    for (const r of store.read(ws, sinceMs)) {
      if (r.kind !== "claude" || !r.tool || (tool !== CallTool.All && r.tool !== tool) || !r.id) continue;
      const rec: ClaudeRecord = r;

      if (rec.event === "PreToolUse") {
        const call: RecentCall = { ws, tool: r.tool, start: rec.at, failed: false, id: r.id };

        if (rec.cls) call.cls = rec.cls;

        if (rec.label) call.label = rec.label;
        open.set(r.id, call);
      } else if (rec.event === "PostToolUse" || rec.event === "PostToolUseFailure") {
        const call = open.get(r.id);

        if (!call) continue;
        open.delete(r.id);
        calls.push({ ...call, end: rec.at, failed: rec.event === "PostToolUseFailure" });
      }
    }

    for (const call of open.values()) {
      if (now - call.start < CALL_OPEN_MAX_MS) calls.push(call);
    }
  }

  return calls.toSorted((a, b) => b.start - a.start).slice(0, limit);
}

export interface CallsView {
  selected: number;
  offset: number;
  height: number;
  width: number;
  message: string;
  now: number;
}

/** Rows the frame takes beyond the list: top border, header, footer, bottom border. */
export const CALLS_CHROME = 4;

const LEGEND = legendOf(Keyset.checksRecent, { [Action.Down]: "select" });
const AGO_COLUMNS = 10;
const WS_COLUMNS = 24;
const RESULT_COLUMNS = 10;
const TIME_COLUMNS = 7;
const CLASS_COLUMNS = 9;
const TOOL_COLUMNS = 12;

const resultOf = (c: RecentCall) => (c.end === undefined ? "▶ running" : c.failed ? "✗ failed" : "✓ ok");

const colorOf = (c: RecentCall): Color => (c.end === undefined ? "blue" : c.failed ? "red" : "green");

const callText = (c: RecentCall, now: number, all: boolean) =>
  [
    cell(`${formatDuration(now - c.start)} ago`, AGO_COLUMNS),
    cell(c.ws.slice(0, WS_COLUMNS), WS_COLUMNS),
    ...(all ? [cell(stripControl(c.tool).slice(0, TOOL_COLUMNS), TOOL_COLUMNS)] : []),
    cell(resultOf(c), RESULT_COLUMNS),
    cell(c.end === undefined ? "-" : formatDuration(c.end - c.start), TIME_COLUMNS),
    cell(c.cls ?? "", CLASS_COLUMNS),
    stripControl(c.label ?? "(no label)"),
  ].join(" ");

/** Totals for the bottom border: calls, failures and the time they took. */
export function callTotals(rows: readonly RecentCall[]): string {
  const failed = rows.filter((c) => c.failed).length;
  const ms = rows.reduce((sum, c) => sum + (c.end === undefined ? 0 : c.end - c.start), 0);

  return `${rows.length} calls · ${failed} failed · took ${formatDuration(ms)}`;
}

/** The recent calls view as screen rows: newest first. Pure, so it is snapshot-tested. */
export function renderCalls(rows: readonly RecentCall[], tool: CallTool, { selected, offset, height, width, message, now }: CallsView): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - CALLS_CHROME);
  const head = [cell("started", AGO_COLUMNS), cell("workspace", WS_COLUMNS), ...(tool === CallTool.All ? [cell("tool", TOOL_COLUMNS)] : []), cell("result", RESULT_COLUMNS), cell("took", TIME_COLUMNS), cell("class", CLASS_COLUMNS), "what"].join(" ");
  const visible = rows.slice(offset, offset + body);

  const lines = visible.map((c, i) => {
    const text = fit(callText(c, now, tool === CallTool.All), inner);

    return boxRow(offset + i === selected ? inverse(text) : colorize(text, colorOf(c)));
  });

  const empty = `no ${tool === CallTool.All ? "tool" : tool} calls in this window`;
  const padding = Array.from({ length: body - visible.length }, (_, i) => boxRow(rows.length === 0 && i === 0 ? dim(fit(empty, inner)) : fit("", inner)));
  const footer = message.startsWith("error: ") ? colorize(fit(message, inner), "red") : message ? bold(fit(message, inner)) : dim(fit(LEGEND, inner));

  return [boxTop(`Recent ${tool === CallTool.All ? "tool" : tool} calls (1h)`, width), boxRow(dim(fit(head, inner))), ...lines, ...padding, boxRow(footer), boxBottom(width, callTotals(rows), "blue")];
}
