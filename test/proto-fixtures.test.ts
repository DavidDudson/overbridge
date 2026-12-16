import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { CLAUDE_EVENTS } from "../src/history";
import { FIXTURES_DIR, mcpTable, type HookCase } from "../tools/proto-fixtures";

const hook: HookCase[] = readdirSync(join(FIXTURES_DIR, "hook")).map((file) => JSON.parse(readFileSync(join(FIXTURES_DIR, "hook", file), "utf8")));

describe("fixture corpus", () => {
  test("covers every hook event", () => {
    expect(new Set(hook.map((f) => f.input.hook_event_name))).toEqual(new Set(CLAUDE_EVENTS));
  });

  test("the MCP tool table the Rust server embeds is current", () => {
    expect(JSON.parse(readFileSync(join(FIXTURES_DIR, "..", "mcp-tools.json"), "utf8"))).toEqual(mcpTable());
  });
});
