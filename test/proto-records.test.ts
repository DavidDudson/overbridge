import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { workspaceFault } from "../src/state";
import { FIXTURES_DIR } from "../tools/proto-fixtures";

const dir = (kind: string) => join(FIXTURES_DIR, kind);
const files = (kind: string) => readdirSync(dir(kind)).map((f) => join(dir(kind), f));
const text = (path: string) => readFileSync(path, "utf8");

describe("state, agent and history fixtures", () => {
  test("a state file is formatted as the TypeScript writer formats it", () => {
    for (const path of files("state")) expect(JSON.stringify(JSON.parse(text(path)), null, 2) + "\n").toBe(text(path));
  });

  test("every workspace of the full state passes the TypeScript shape check", () => {
    const state = JSON.parse(text(join(dir("state"), "full.json")));

    // SAFETY: full.json holds only workspace records, and workspaceFault reads them as it would a state.json entry.
    for (const ws of Object.values(state.workspaces)) expect(workspaceFault(ws as never)).toBeUndefined();
  });

  test("an agent file is formatted as the hook formats it", () => {
    for (const path of files("agent")) expect(JSON.stringify(JSON.parse(text(path)))).toBe(text(path));
  });

  test("every history line is formatted as the store formats it", () => {
    const lines = text(join(dir("history"), "all-kinds.jsonl")).trimEnd().split("\n");

    expect(lines.length).toBe(28);

    for (const line of lines) expect(JSON.stringify(JSON.parse(line))).toBe(line);
  });
});
