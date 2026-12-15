import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { CLAUDE_EVENTS } from "../src/history";
import { FIXTURES_DIR, GUARD_CASES, HOOK_CASES, MCP_CASES, mcpTable, judge, runHook, runMcp, type GuardCase, type HookCase, type McpCase, type HookResult, type Verdict } from "../tools/proto-fixtures";
import type { JsonValue } from "../src/json";

const load = <T extends { name: string }>(kind: string): T[] =>
  // SAFETY: the files are written by tools/record-fixtures.ts from the case types
  readdirSync(join(FIXTURES_DIR, kind)).map((file) => JSON.parse(readFileSync(join(FIXTURES_DIR, kind, file), "utf8")));

const names = (xs: { name: string }[]) => xs.map((x) => x.name).sort();

const guard = load<GuardCase & { expect: Verdict; store?: JsonValue }>("guard");
const hook = load<HookCase & { expect: HookResult }>("hook");
const mcp = load<McpCase & { expect: JsonValue }>("mcp");

describe("fixture corpus", () => {
  test("has a fixture for every case and nothing stale", () => {
    expect(names(guard)).toEqual(names(GUARD_CASES));
    expect(names(hook)).toEqual(names(HOOK_CASES));
    expect(names(mcp)).toEqual(names(MCP_CASES));
  });

  test("covers every hook event and 40+ guard verdicts of each kind", () => {
    expect(new Set(hook.map((f) => f.input.hook_event_name))).toEqual(new Set(CLAUDE_EVENTS));
    expect(guard.length).toBeGreaterThanOrEqual(40);

    for (const verdict of ["allow", "block", "nudge"]) expect(guard.filter((f) => f.expect.verdict === verdict).length).toBeGreaterThan(3);
  });
});

describe("replay: the TypeScript implementation still does what was recorded", () => {
  test.each(guard.map((f) => [f.name, f] as const))("guard %s", (_name, f) => {
    const got = judge(f);

    expect(got.expect).toEqual(f.expect);
    expect(got.store).toEqual(f.store);
  });

  test.each(hook.map((f) => [f.name, f] as const))("hook %s", async (_name, f) => {
    expect(await runHook(f)).toEqual(f.expect);
  });

  test("the MCP tool table the Rust server embeds is current", () => {
    expect(JSON.parse(readFileSync(join(FIXTURES_DIR, "..", "mcp-tools.json"), "utf8"))).toEqual(mcpTable());
  });

  test.each(mcp.map((f) => [f.name, f] as const))("mcp %s", async (_name, f) => {
    expect(await runMcp(f)).toEqual(f.expect);
  });
});
