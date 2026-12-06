import { bashClass, type DenialRecord, type DenialSource, type HistoryRecord, type HistoryStore, historyStore } from "./history";
import { isJsonString, type JsonObject } from "./json";

/**
 * Tool denials: what refused a tool call, recorded in the workspace's history so the `@perf` Stats tab, `overbridge history`
 * and the stats export can show which rules fire and whether a change to them cuts denials. The guard writes its own
 * (`recordGuardDenial`); a classifier, permission or user refusal arrives as a `PostToolUseFailure` (`failureDenial`). Nothing of the
 * prompt or the command is kept. The agent hook imports this, so it imports `history.ts` and `json.ts` only.
 */

const MAX_REASON = 160;

/** Paths, hashes and numbers collapse, so one rule with different arguments is one case. */
export function normalizeReason(text: string): string {
  return text
    .replace(/^overbridge guard:\s*/, "")
    // the guard quotes the refused command back as the one to run instead; the command (and any secret in it) is never kept
    .replace(/(run exactly: )`[^`]*`/g, "$1`<command>`")
    .replace(/(?<![\w<>])(?:~|\.{1,2})?\/[\w.@~+-][^\s'"`),;:]*/g, "<path>")
    .replace(/\b[0-9a-f]{7,40}\b/g, "<hash>")
    .replace(/\b\d+\b/g, "<n>")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, MAX_REASON);
}

/**
 * `guard:<first six words of the reason>`, or `<source>:<tool>` for the other sources, whose reason is fixed wording: the same
 * input gives the same id on every machine and run.
 */
export function ruleId(source: DenialSource, tool: string, reason: string): string {
  const words = reason.toLowerCase().replace(/[^a-z0-9]+/g, " ").trim().split(" ").filter(Boolean);

  return `${source}:${source === "guard" ? words.slice(0, 6).join("-") || "unknown" : tool.toLowerCase() || "unknown"}`;
}

/** The wording kept for a refusal that is not the guard's, since Claude's text may quote the command. */
const FIXED_REASON: Record<Exclude<DenialSource, "guard">, string> = {
  user: "the user rejected the tool call",
  classifier: "the permission classifier blocked the tool call",
  permission: "a permission rule denied the tool call",
};

const make = (at: number, source: DenialSource, tool: string, reason: string, command?: string): DenialRecord => {
  const record: DenialRecord = { kind: "denial", at, source, tool, rule: ruleId(source, tool, reason), reason };

  if (tool === "Bash" && command !== undefined) record.cls = bashClass(command);

  return record;
};

/** The call a hook payload describes. */
export interface DeniedCall {
  tool_name?: string | undefined;
  tool_input?: JsonObject | undefined;
}

const commandOf = (call: DeniedCall) => (isJsonString(call.tool_input?.command) ? call.tool_input.command : undefined);

/** The record for a call the guard blocked with `reason`. */
export const guardDenial = (call: DeniedCall, reason: string, at = Date.now()): DenialRecord => make(at, "guard", call.tool_name || "?", normalizeReason(reason), commandOf(call));

/**
 * Who refused, read from a `PostToolUseFailure`'s error text; undefined for an ordinary failure, an interrupt, or the guard's own block (already
 * recorded by the guard). Best effort on Claude's wording: a text it does not recognise is not counted.
 */
export function failureSource(error: string | undefined, interrupt = false): Exclude<DenialSource, "guard"> | undefined {
  if (!error || interrupt || /overbridge guard:/.test(error)) return undefined;

  // Claude's own wording opens the text: a command's stderr (`cat: x: Permission denied`) sits after an exit-code line, and is not a refusal
  const head = error.trimStart().slice(0, 300);

  if (/^(?:the )?user (?:doesn't|does not|didn't) want|^(?:the )?(?:tool use|tool call) was rejected by the user/i.test(head)) return "user";

  if (/^permission[^\n]*\b(?:denied|blocked)\b/i.test(head) && /classifier|auto[- ]mode/i.test(head)) return "classifier";

  if (/^permission (?:to use|for)[^\n]*\b(?:denied|not allowed)\b|^(?:denied by|blocked by)[^\n]*\b(?:permission|rule)\b/i.test(head)) return "permission";

  return undefined;
}

/** The record for a `PostToolUseFailure` payload that is a refusal, else undefined. */
export function failureDenial(input: DeniedCall & { error?: string | undefined; is_interrupt?: boolean | undefined }, at = Date.now()): DenialRecord | undefined {
  const source = failureSource(input.error, input.is_interrupt === true);

  return source && make(at, source, input.tool_name || "?", FIXED_REASON[source], commandOf(input));
}

/** Append a refusal to `ws`'s history; never throws, since a recorder must not get in the way of the call. */
export function recordDenial(ws: string, record: DenialRecord, store: HistoryStore = historyStore()): void {
  if (!ws) return;

  try {
    store.append(ws, record);
  } catch {
    // best effort
  }
}

/** One case: a source and a rule, across the workspaces it hit. */
export interface DenialRow {
  source: DenialSource;
  rule: string;
  /** The newest record's reason. */
  reason: string;
  count: number;
  /** The workspaces it hit, sorted. */
  workspaces: string[];
  /** The tools and Bash classes it refused, sorted. */
  tools: string[];
  commandClasses: string[];
  firstAt: number;
  lastAt: number;
}

const caseKey = (source: string, rule: string) => `${source}\0${rule}`;

/** Most refused first, then newest, then by rule. */
const byCount = (a: DenialRow, b: DenialRow) => b.count - a.count || b.lastAt - a.lastAt || a.rule.localeCompare(b.rule);

/** The cases in each workspace's records at or after `since`. */
export function denialRows(workspaces: readonly { ws: string; records: readonly HistoryRecord[] }[], since = 0): DenialRow[] {
  const rows = new Map<string, DenialRow>();

  for (const { ws, records } of workspaces) {
    for (const r of records) {
      if (r.kind !== "denial" || r.at < since) continue;
      const key = caseKey(r.source, r.rule);
      const row = rows.get(key) ?? { source: r.source, rule: r.rule, reason: r.reason, count: 0, workspaces: [], tools: [], commandClasses: [], firstAt: r.at, lastAt: r.at };

      if (r.at >= row.lastAt) row.reason = r.reason;
      row.count++;
      row.firstAt = Math.min(row.firstAt, r.at);
      row.lastAt = Math.max(row.lastAt, r.at);

      if (!row.workspaces.includes(ws)) row.workspaces.push(ws);

      if (!row.tools.includes(r.tool)) row.tools.push(r.tool);

      if (r.cls && !row.commandClasses.includes(r.cls)) row.commandClasses.push(r.cls);
      rows.set(key, row);
    }
  }

  return [...rows.values()].map((r) => ({ ...r, workspaces: r.workspaces.sort(), tools: r.tools.sort(), commandClasses: r.commandClasses.sort() })).sort(byCount);
}

/** Row lists from several folds (one per workspace) added into one. */
export function mergeDenialRows(lists: readonly (readonly DenialRow[])[]): DenialRow[] {
  const rows = new Map<string, DenialRow>();

  for (const row of lists.flat()) {
    const key = caseKey(row.source, row.rule);
    const prev = rows.get(key);

    if (!prev) {
      rows.set(key, { ...row, workspaces: [...row.workspaces], tools: [...row.tools], commandClasses: [...row.commandClasses] });
      continue;
    }

    const newer = row.lastAt >= prev.lastAt;
    rows.set(key, {
      ...prev,
      reason: newer ? row.reason : prev.reason,
      count: prev.count + row.count,
      workspaces: [...new Set([...prev.workspaces, ...row.workspaces])].sort(),
      tools: [...new Set([...prev.tools, ...row.tools])].sort(),
      commandClasses: [...new Set([...prev.commandClasses, ...row.commandClasses])].sort(),
      firstAt: Math.min(prev.firstAt, row.firstAt),
      lastAt: Math.max(prev.lastAt, row.lastAt),
    });
  }

  return [...rows.values()].sort(byCount);
}

export type DenialSort = "count" | "last" | "workspaces";

export const DENIAL_SORTS: readonly DenialSort[] = ["count", "last", "workspaces"];

/** The rows ordered by `sort` (largest or newest first, then the default order). */
export function sortDenials(rows: readonly DenialRow[], sort: DenialSort): DenialRow[] {
  const key = (r: DenialRow) => (sort === "last" ? r.lastAt : sort === "workspaces" ? r.workspaces.length : r.count);

  return [...rows].sort((a, b) => key(b) - key(a) || byCount(a, b));
}
