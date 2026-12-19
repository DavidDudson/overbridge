/**
 * What each tool call was, cost and led to, folded from the history records the hook writes. Pure: `callRows` pairs a
 * call's start and end (and reads the pattern, output size and failure class the hook added), the tallies fold the rows
 * into the views `overbridge history --by patterns|output|retries|repl|chains|failures|scripts|gates` prints. Records written before the
 * hook added those fields still count; they just have no pattern, so they are grouped by label.
 */
import type { ContextCall } from "./context-track";
import { type ClaudeRecord, type HistoryRecord, type ScriptProfile } from "./history";

export interface CallRow {
  ws: string;
  id: string;
  tool: string;
  /** `bashLabel`: the program and subcommand; the first word of a pattern. */
  label: string;
  pattern: string | undefined;
  start: number;
  end: number;
  turn: number;
  failed: boolean;
  fail: string | undefined;
  out: number;
  err: number;
  lines: number;
  script: ScriptProfile | undefined;
  /** The REPL call this call ran inside, when its span lies within one. */
  repl: string | undefined;
  /** Where the call sat in the context (`context` records), when the turn's transcript was read. */
  ctx: ContextCall | undefined;
}

/** The context a call was recorded with, by call id. */
export function contextByCall(records: readonly HistoryRecord[]): Map<string, ContextCall> {
  const out = new Map<string, ContextCall>();

  for (const r of records) if (r.kind === "context") for (const c of r.calls) out.set(c.id, c);

  return out;
}

const isCall = (r: HistoryRecord): r is ClaudeRecord & { id: string; tool: string } =>
  r.kind === "claude" && (r.event === "PreToolUse" || r.event === "PostToolUse" || r.event === "PostToolUseFailure") && r.id !== undefined && r.tool !== undefined;

/** The finished calls of one workspace's records, in start order, each tied to the REPL call that ran it. */
export function callRows(ws: string, records: readonly HistoryRecord[]): CallRow[] {
  const open = new Map<string, { at: number; turn: number; r: ClaudeRecord }>();
  const contexts = contextByCall(records);
  const rows: CallRow[] = [];
  let turn = 0;

  for (const r of records) {
    if (r.kind === "claude" && r.event === "UserPromptSubmit") turn++;

    if (!isCall(r)) continue;

    if (r.event === "PreToolUse") {
      open.set(r.id, { at: r.at, turn, r });
      continue;
    }

    const pre = open.get(r.id);

    if (!pre) continue;

    open.delete(r.id);
    rows.push({
      ws,
      id: r.id,
      tool: r.tool,
      label: pre.r.label ?? r.label ?? "",
      pattern: pre.r.pattern,
      start: pre.at,
      end: r.at,
      turn: pre.turn,
      failed: r.event === "PostToolUseFailure",
      fail: r.fail,
      out: r.out ?? 0,
      err: r.err ?? 0,
      lines: r.lines ?? 0,
      script: pre.r.script,
      repl: undefined,
      ctx: contexts.get(r.id),
    });
  }

  rows.sort((a, b) => a.start - b.start || a.end - b.end);

  const repls = rows.filter((r) => r.tool === "REPL");

  for (const row of rows) {
    if (row.tool === "REPL") continue;

    row.repl = repls.find((p) => p.start <= row.start && row.end <= p.end)?.id;
  }

  return rows;
}