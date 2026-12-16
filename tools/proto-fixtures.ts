/**
 * Golden fixtures for the Rust port: each file in `proto/fixtures` holds one input and what the TypeScript
 * implementation did with it. `bun tools/record-fixtures.ts` writes only the tool table (`proto/mcp-tools.json`); the Rust crates read the fixtures.
 * The guard, orchestrator, agy, hook and mcp folders were recorded from the TypeScript implementation before it was removed: the Rust crates own them now, and a rule change edits the JSON with its test. Inputs are synthetic: no real prompt or command text.
 */
import { join } from "node:path";
import type { JsonObject, JsonValue } from "../src/json";
import { EXAMPLES, HINTS, TOOLS } from "../src/native-tools";

export const FIXTURES_DIR = join(import.meta.dir, "..", "proto", "fixtures");

type HookPayload = JsonObject & { hook_event_name: string };

export interface HookCase {
  name: string;
  input: HookPayload;
}

/** A plain-JSON copy of `value`: what a fixture file holds and what a replay compares. */
export function toJson<T extends object | null>(value: T): JsonValue {
  // SAFETY: JSON.parse of JSON.stringify output is JSON by construction
  return JSON.parse(JSON.stringify(value));
}

/** The tool table the Rust MCP server is built from: every row, the failure hints and the example values, as `proto/mcp-tools.json`. */
export function mcpTable(): JsonValue {
  return toJson({
    tools: TOOLS,
    hints: HINTS.map((h) => ({ tool: h.tool, match: { source: h.match.source, flags: h.match.flags }, hint: h.hint })),
    examples: Object.fromEntries(EXAMPLES),
  });
}

