/**
 * The pure parts of `just bench-hooks`: the synthetic payload corpus, the A/B schedule, the statistics and the
 * report. Payloads carry shape only (event, tool, field names), never real prompt or command text.
 */
import type { JsonObject } from "../src/json";

/** `hook` is the recorder every event runs; `guard` is the PreToolUse guard that records too (`guard --record`). */
export type HookCommand = "hook" | "guard" | "agent-gate";

export interface Payload {
  id: string;
  command: HookCommand;
  input: JsonObject;
}

const base = { cwd: "/w/ws1/app", session_id: "bench" };
const pre = (tool: string, tool_input: JsonObject): Payload => ({ id: `pre-${tool.toLowerCase()}`, command: "guard", input: { ...base, hook_event_name: "PreToolUse", tool_name: tool, tool_input, tool_use_id: "t1" } });

export const CORPUS: readonly Payload[] = [
  pre("Bash", { command: "ls" }),
  pre("Read", { file_path: "/w/ws1/app/a.ts" }),
  pre("Edit", { file_path: "/w/ws1/app/a.ts", old_string: "a", new_string: "b" }),
  pre("Write", { file_path: "/w/ws1/app/a.ts", content: "x" }),
  pre("REPL", { code: "1" }),
  pre("Agent", { description: "d", prompt: "p", subagent_type: "general-purpose" }),
  { id: "post-bash", command: "hook", input: { ...base, hook_event_name: "PostToolUse", tool_name: "Bash", tool_input: { command: "ls" }, tool_response: { stdout: "a\n" }, tool_use_id: "t1" } },
  { id: "user-prompt-submit", command: "hook", input: { ...base, hook_event_name: "UserPromptSubmit", prompt: "p" } },
  { id: "stop", command: "hook", input: { ...base, hook_event_name: "Stop", stop_hook_active: false } },
  { id: "session-start", command: "hook", input: { ...base, hook_event_name: "SessionStart", source: "startup" } },
  { id: "agent-gate", command: "agent-gate", input: { ...base, hook_event_name: "PreToolUse", tool_name: "Agent", tool_input: { description: "d", prompt: "p", subagent_type: "general-purpose" }, tool_use_id: "t1" } },
];

export type Arm = "a" | "b";

/** Runs strictly alternate (a, b, a, b, ...) so drift in machine load hits both arms alike. */
export const schedule = (n: number): Arm[] => Array.from({ length: 2 * n }, (_, i) => (i % 2 === 0 ? "a" : "b"));

/** Nearest-rank percentile of an ascending list; `p` in (0, 100]. */
export function percentile(sorted: readonly number[], p: number): number {
  if (sorted.length === 0) return Number.NaN;
  const rank = Math.ceil((p / 100) * sorted.length);

  return sorted[Math.min(sorted.length, Math.max(1, rank)) - 1] ?? Number.NaN;
}

export interface Stats {
  n: number;
  p50: number;
  p95: number;
  max: number;
}

export function summarize(samples: readonly number[]): Stats {
  const sorted = [...samples].sort((x, y) => x - y);

  return { n: sorted.length, p50: percentile(sorted, 50), p95: percentile(sorted, 95), max: percentile(sorted, 100) };
}

export type Temp = "cold" | "warm";

export interface Row {
  id: string;
  temp: Temp;
  a: Stats;
  b: Stats;
}

/** Median of b minus median of a: with the same build on both arms it is the noise floor. */
export const p50Delta = (row: Row): number => row.b.p50 - row.a.p50;

const ms = (x: number) => x.toFixed(1);

/** A markdown table of rows: the baseline that `docs/bench/` commits. */
export function renderTable(rows: readonly Row[]): string {
  const head = ["| payload | temp | n | a p50 | a p95 | a max | b p50 | b p95 | b max | b-a p50 |", "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"];
  const body = rows.map((r) => `| ${r.id} | ${r.temp} | ${r.a.n} | ${ms(r.a.p50)} | ${ms(r.a.p95)} | ${ms(r.a.max)} | ${ms(r.b.p50)} | ${ms(r.b.p95)} | ${ms(r.b.max)} | ${ms(p50Delta(r))} |`);

  return [...head, ...body].join("\n") + "\n";
}
