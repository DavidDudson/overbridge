/**
 * What each tool call was, cost and led to, folded from the history records the hook writes. Pure: `callRows` pairs a
 * call's start and end (and reads the pattern, output size and failure class the hook added), the tallies fold the rows
 * into the views `overbridge history --by patterns|output|retries|repl|chains|failures|scripts|gates` prints. Records written before the
 * hook added those fields still count; they just have no pattern, so they are grouped by label.
 */
import { INTERPRETERS } from "./bash-pattern";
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

/** A character count as an approximate token count (about 3.5 characters a token, rounded up). */
export const approxTokens = (chars: number) => Math.ceil(chars / 3.5);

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

const p = (sorted: readonly number[], q: number) => (sorted.length ? sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))]! : 0);

export interface PatternTally {
  pattern: string;
  count: number;
  ms: number;
  p50: number;
  p95: number;
  failed: number;
  /** Calls that ran inside a REPL script. */
  inRepl: number;
  outChars: number;
}

const keyOf = (r: CallRow) => r.pattern ?? (r.label ? `(${r.label})` : "(unknown)");

/** Bash calls grouped by pattern, most-called first. Calls with no recorded pattern group under their label in parentheses. */
export function patternTallies(rows: readonly CallRow[]): PatternTally[] {
  const groups = new Map<string, CallRow[]>();

  for (const r of rows) if (r.tool === "Bash") groups.set(keyOf(r), [...(groups.get(keyOf(r)) ?? []), r]);

  return [...groups].map(([pattern, list]) => {
    const d = list.map((r) => r.end - r.start).sort((a, b) => a - b);

    return {
      pattern,
      count: list.length,
      ms: d.reduce((s, x) => s + x, 0),
      p50: p(d, 0.5),
      p95: p(d, 0.95),
      failed: list.filter((r) => r.failed).length,
      inRepl: list.filter((r) => r.repl !== undefined).length,
      outChars: list.reduce((s, r) => s + r.out + r.err, 0),
    };
  }).sort((a, b) => b.count - a.count || b.ms - a.ms);
}

export interface OutputTally {
  key: string;
  count: number;
  chars: number;
  tokens: number;
  max: number;
}

/** What returned the most to context: every tool, Bash by pattern, ranked by total approximate tokens. Calls with no recorded size are left out. */
export function outputTallies(rows: readonly CallRow[]): OutputTally[] {
  const groups = new Map<string, number[]>();

  for (const r of rows) {
    if (r.out + r.err === 0 && !r.lines) continue;

    const key = r.tool === "Bash" ? keyOf(r) : r.tool;

    groups.set(key, [...(groups.get(key) ?? []), r.out + r.err]);
  }

  return [...groups].map(([key, sizes]) => {
    const chars = sizes.reduce((s, x) => s + x, 0);

    return { key, count: sizes.length, chars, tokens: approxTokens(chars), max: Math.max(...sizes) };
  }).sort((a, b) => b.chars - a.chars);
}

export interface RetryTally {
  label: string;
  calls: number;
  failed: number;
  /** After a failure, the next Bash call of the turn: the same pattern, the same program with another pattern, or another program. */
  same: number;
  tweaked: number;
  other: number;
  /** The call that failed was the last of its turn. */
  last: number;
}

/** For each program, what followed its failures. */
export function retryTallies(rows: readonly CallRow[]): RetryTally[] {
  const bash = rows.filter((r) => r.tool === "Bash");
  const tallies = new Map<string, RetryTally>();

  bash.forEach((r, i) => {
    const t = tallies.get(r.label) ?? { label: r.label || "(unknown)", calls: 0, failed: 0, same: 0, tweaked: 0, other: 0, last: 0 };

    t.calls++;
    tallies.set(r.label, t);

    if (!r.failed) return;

    t.failed++;

    const next = bash.slice(i + 1).find((n) => n.ws === r.ws && n.turn === r.turn && n.start >= r.end);

    if (!next) t.last++;
    else if (next.label === r.label && next.pattern === r.pattern) t.same++;
    else if (next.label === r.label) t.tweaked++;
    else t.other++;
  });

  return [...tallies.values()].filter((t) => t.failed > 0).sort((a, b) => b.failed - a.failed);
}

export interface ReplTally {
  /** REPL calls, and the Bash calls that ran inside one. */
  replCalls: number;
  replMs: number;
  bashCalls: number;
  innerBash: number;
  innerMs: number;
  /** The patterns that ran most inside a REPL script. */
  top: PatternTally[];
  /** The most Bash calls one REPL call made. */
  maxInner: number;
}

/** How much of the Bash traffic is REPL scripts calling `$`, and what they run. */
export function replTally(rows: readonly CallRow[]): ReplTally {
  const bash = rows.filter((r) => r.tool === "Bash");
  const inner = bash.filter((r) => r.repl !== undefined);
  const repls = rows.filter((r) => r.tool === "REPL");
  const per = new Map<string, number>();

  for (const r of inner) per.set(r.repl!, (per.get(r.repl!) ?? 0) + 1);

  return {
    replCalls: repls.length,
    replMs: repls.reduce((s, r) => s + r.end - r.start, 0),
    bashCalls: bash.length,
    innerBash: inner.length,
    innerMs: inner.reduce((s, r) => s + r.end - r.start, 0),
    top: patternTallies(inner).slice(0, 15),
    maxInner: Math.max(0, ...per.values()),
  };
}

export interface ChainTally {
  pattern: string;
  runs: number;
  calls: number;
  max: number;
  ms: number;
}

/** Runs of three or more Bash calls in one turn with the same pattern, with no other call between them: candidates for one call. */
export function chainTallies(rows: readonly CallRow[], minRun = 3): ChainTally[] {
  const bash = rows.filter((r) => r.tool === "Bash");
  const out = new Map<string, ChainTally>();
  let i = 0;

  while (i < bash.length) {
    let j = i;

    while (j + 1 < bash.length && bash[j + 1]!.ws === bash[i]!.ws && bash[j + 1]!.turn === bash[i]!.turn && keyOf(bash[j + 1]!) === keyOf(bash[i]!)) j++;

    if (j - i + 1 >= minRun) {
      const key = keyOf(bash[i]!);
      const t = out.get(key) ?? { pattern: key, runs: 0, calls: 0, max: 0, ms: 0 };

      t.runs++;
      t.calls += j - i + 1;
      t.max = Math.max(t.max, j - i + 1);
      t.ms += bash.slice(i, j + 1).reduce((s, r) => s + r.end - r.start, 0);
      out.set(key, t);
    }

    i = j + 1;
  }

  return [...out.values()].sort((a, b) => b.calls - a.calls);
}

export interface FailureTally {
  label: string;
  fail: string;
  count: number;
}

/** Failed calls by program and failure class. Calls with no recorded class show as `unclassified`. */
export function failureTallies(rows: readonly CallRow[]): FailureTally[] {
  const out = new Map<string, FailureTally>();

  for (const r of rows) {
    if (!r.failed) continue;

    const label = r.tool === "Bash" ? r.label || "(unknown)" : r.tool;
    const fail = r.fail ?? "unclassified";
    const key = `${label}\0${fail}`;
    const t = out.get(key) ?? { label, fail, count: 0 };

    t.count++;
    out.set(key, t);
  }

  return [...out.values()].sort((a, b) => b.count - a.count);
}

export interface GateTally {
  /** `git commit` or `git push`: the calls a hook may run on, bare or inside a chain (a call with both counts under each). */
  gate: string;
  calls: number;
  ms: number;
  p50: number;
  p95: number;
  /** Calls with a passing `overbridge check` earlier in the same turn, whatever was edited since: an upper bound on what a hook rerunning that check could skip. */
  afterCheck: number;
  afterCheckMs: number;
}

/** The label `bashLabel` gives a check call. */
const CHECK_LABEL = "overbridge check";

const GATES = [
  ["git commit", /(?:^|[\s;&|(])git(?:\s+-\S+(?:\s+\S+)?)*\s+commit(?![\w-])/],
  ["git push", /(?:^|[\s;&|(])git(?:\s+-\S+(?:\s+\S+)?)*\s+push(?![\w-])/],
] as const;

/** Bash calls that commit or push (alone or chained), with the time of those that came after a passing check in their turn. Time is the whole call's: a hook's share is not separable from it. A call with no recorded pattern is matched by its label. */
export function gateTallies(rows: readonly CallRow[]): GateTally[] {
  const bash = rows.filter((r) => r.tool === "Bash");
  const followsCheck = (r: CallRow) => bash.some((c) => c.ws === r.ws && c.turn === r.turn && c.label === CHECK_LABEL && !c.failed && c.end <= r.start);

  return GATES.flatMap(([gate, re]) => {
    const list = bash.filter((r) => re.test(r.pattern ?? r.label));

    if (list.length === 0) return [];

    const d = list.map((r) => r.end - r.start).sort((x, y) => x - y);
    const followers = list.filter(followsCheck);

    return [{
      gate,
      calls: list.length,
      ms: d.reduce((s, x) => s + x, 0),
      p50: p(d, 0.5),
      p95: p(d, 0.95),
      afterCheck: followers.length,
      afterCheckMs: followers.reduce((s, r) => s + r.end - r.start, 0),
    }];
  }).sort((x, y) => y.ms - x.ms);
}

export interface ScriptTally {
  interp: string;
  calls: number;
  /** Workspaces that ran at least one call. */
  workspaces: number;
  /** Calls whose script handles JSON (a json module or load/dump/parse/stringify). */
  json: number;
  /** JSON calls that also write files: the rewrite scripts `json edit` would replace. */
  jsonRewrites: number;
  /** JSON calls that only read. */
  jsonReads: number;
  /** Calls that write files, JSON or not. */
  writes: number;
  /** Calls with no readable script body (a script file, `-m`, stdin). */
  unprofiled: number;
  failed: number;
  ms: number;
  p50: number;
  p95: number;
  /** The imports seen most, with their call counts. */
  imports: [string, number][];
}

/** Interpreter calls grouped by interpreter: how many handle JSON, how many rewrite files, from the script profile the hook records. */
export function scriptTallies(rows: readonly CallRow[]): ScriptTally[] {
  const groups = new Map<string, CallRow[]>();

  for (const r of rows) {
    if (r.tool !== "Bash") continue;

    const interp = r.script?.interp ?? (INTERPRETERS.test(r.label) ? r.label : undefined);

    if (interp) groups.set(interp, [...(groups.get(interp) ?? []), r]);
  }

  return [...groups].map(([interp, list]) => {
    const d = list.map((r) => r.end - r.start).sort((a, b) => a - b);
    const imports = new Map<string, number>();

    for (const r of list) for (const i of r.script?.imports ?? []) imports.set(i, (imports.get(i) ?? 0) + 1);

    const json = list.flatMap((r) => (r.script?.json ? [r.script] : []));

    return {
      interp,
      calls: list.length,
      workspaces: new Set(list.map((r) => r.ws)).size,
      json: json.length,
      jsonRewrites: json.filter((s) => s.writes > 0).length,
      jsonReads: json.filter((s) => s.writes === 0).length,
      writes: list.filter((r) => (r.script?.writes ?? 0) > 0).length,
      unprofiled: list.filter((r) => !r.script || r.script.bytes === 0).length,
      failed: list.filter((r) => r.failed).length,
      ms: d.reduce((s, x) => s + x, 0),
      p50: p(d, 0.5),
      p95: p(d, 0.95),
      imports: [...imports].sort((a, b) => b[1] - a[1]).slice(0, 5),
    };
  }).sort((a, b) => b.calls - a.calls);
}

export const CALL_VIEWS = ["patterns", "output", "retries", "repl", "chains", "failures", "scripts", "gates"] as const;

export type CallView = (typeof CALL_VIEWS)[number];

/** Whether `by` names a call view (`--by patterns|output|retries|repl|chains|failures|scripts|gates`). */
export const isCallView = (by: string | undefined): by is CallView => CALL_VIEWS.some((v) => v === by);

export const secs = (ms: number) => (ms >= 10_000 ? `${Math.round(ms / 1000)}s` : `${(ms / 1000).toFixed(1)}s`);

const kilo = (n: number) => (n >= 10_000 ? `${Math.round(n / 1000)}k` : String(n));

const cut = (s: string, n = 90) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);

const num = (n: number, width: number) => String(n).padStart(width);

export type CallViewData = PatternTally[] | OutputTally[] | RetryTally[] | ReplTally | ChainTally[] | FailureTally[] | ScriptTally[] | GateTally[];

const DATA: Record<CallView, (rows: readonly CallRow[]) => CallViewData> = {
  patterns: patternTallies,
  output: outputTallies,
  retries: retryTallies,
  repl: replTally,
  chains: (rows) => chainTallies(rows),
  failures: failureTallies,
  scripts: scriptTallies,
  gates: gateTallies,
};

/** The data of one view, for `--json`. */
export const callView = (view: CallView, rows: readonly CallRow[]): CallViewData => DATA[view](rows);

type Renderer = (rows: readonly CallRow[], limit: number) => string[];

const patternLines: Renderer = (rows, limit) => {
  const bash = rows.filter((r) => r.tool === "Bash");
  const known = bash.filter((r) => r.pattern !== undefined).length;

  return [
    `Bash calls by pattern (${known} of ${bash.length} calls have a pattern; the rest are grouped by label)`,
    "  calls   total    p50    p95  fail  repl  pattern",
    ...patternTallies(rows).slice(0, limit).map((t) => `  ${num(t.count, 5)} ${secs(t.ms).padStart(7)} ${secs(t.p50).padStart(6)} ${secs(t.p95).padStart(6)} ${num(t.failed, 5)} ${num(t.inRepl, 5)}  ${cut(t.pattern)}`),
  ];
};

const outputLines: Renderer = (rows, limit) => [
  "what came back to context, approximate tokens (calls with a recorded size only)",
  "  calls  tokens    max chars  call",
  ...outputTallies(rows).slice(0, limit).map((t) => `  ${num(t.count, 5)} ${kilo(t.tokens).padStart(7)} ${kilo(t.max).padStart(10)}  ${cut(t.key)}`),
];

const retryLines: Renderer = (rows, limit) => {
  const tallies = retryTallies(rows);

  return [
    "what followed a failed Bash call in the same turn",
    "  calls fail  same tweak other  last  program",
    ...(tallies.length ? tallies.slice(0, limit).map((x) => `  ${num(x.calls, 5)} ${num(x.failed, 4)} ${num(x.same, 5)} ${num(x.tweaked, 5)} ${num(x.other, 5)} ${num(x.last, 5)}  ${x.label}`) : ["  no failed Bash calls"]),
  ];
};

const replLines: Renderer = (rows) => {
  const t = replTally(rows);
  const share = t.bashCalls ? Math.round((100 * t.innerBash) / t.bashCalls) : 0;

  return [
    `REPL calls ${t.replCalls} (${secs(t.replMs)}); Bash calls ${t.bashCalls}, of which ${t.innerBash} (${share}%) ran inside a REPL call (${secs(t.innerMs)}), most in one call ${t.maxInner}`,
    "  calls   total  pattern of the Bash calls made inside REPL",
    ...t.top.map((x) => `  ${num(x.count, 5)} ${secs(x.ms).padStart(7)}  ${cut(x.pattern)}`),
  ];
};

const chainLines: Renderer = (rows, limit) => {
  const tallies = chainTallies(rows);

  return [
    "runs of 3+ Bash calls with the same pattern in one turn: candidates for one call",
    "  runs calls  max   total  pattern",
    ...(tallies.length ? tallies.slice(0, limit).map((x) => `  ${num(x.runs, 4)} ${num(x.calls, 5)} ${num(x.max, 4)} ${secs(x.ms).padStart(7)}  ${cut(x.pattern)}`) : ["  none"]),
  ];
};

const failureLines: Renderer = (rows, limit) => {
  const tallies = failureTallies(rows);

  return [
    "failed calls by program and class",
    "  count  program / class",
    ...(tallies.length ? tallies.slice(0, limit).map((x) => `  ${num(x.count, 5)}  ${x.label}: ${x.fail}`) : ["  none"]),
  ];
};

const gateLines: Renderer = (rows) => {
  const tallies = gateTallies(rows);

  return [
    "Bash calls that commit or push, alone or in a chain; a chained call counts under each (whole-call time; a hook's share is not separable; after check ignores edits since the check)",
    "  calls   total    p50    p95  after check  time after  call",
    ...(tallies.length ? tallies.map((t) => `  ${num(t.calls, 5)} ${secs(t.ms).padStart(7)} ${secs(t.p50).padStart(6)} ${secs(t.p95).padStart(6)} ${num(t.afterCheck, 12)} ${secs(t.afterCheckMs).padStart(10)}  ${t.gate}`) : ["  none"]),
  ];
};

const scriptLines: Renderer = (rows, limit) => {
  const tallies = scriptTallies(rows);

  return [
    "interpreter calls: how many handle JSON and how many of those rewrite files (from the script profile, never the script)",
    "  calls   ws  json rewrite  reads write noprof  fail    p50    p95  interpreter: imports",
    ...(tallies.length
      ? tallies.slice(0, limit).map((x) => `  ${num(x.calls, 5)} ${num(x.workspaces, 4)} ${num(x.json, 5)} ${num(x.jsonRewrites, 7)} ${num(x.jsonReads, 6)} ${num(x.writes, 5)} ${num(x.unprofiled, 6)} ${num(x.failed, 5)} ${secs(x.p50).padStart(6)} ${secs(x.p95).padStart(6)}  ${x.interp}${x.imports.length ? `: ${x.imports.map(([n, c]) => `${n} ${c}`).join(", ")}` : ""}`)
      : ["  no interpreter calls"]),
  ];
};

const LINES: Record<CallView, Renderer> = { patterns: patternLines, output: outputLines, retries: retryLines, repl: replLines, chains: chainLines, failures: failureLines, scripts: scriptLines, gates: gateLines };

/** The text of one view, at most `limit` rows. */
export const callLines = (view: CallView, rows: readonly CallRow[], limit = 25): string[] => (rows.length ? LINES[view](rows, limit) : ["no calls recorded yet"]);