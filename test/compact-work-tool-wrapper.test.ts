import { describe, expect, test } from "bun:test";
import { type Call, isQuiet, isToolWrapper, ToolName } from "../mods/compact-work/hooks/summary";

const repl = (code: string, over: Partial<Call> = {}): Call => ({
  tool: ToolName.Repl,
  input: { code },
  output: undefined,
  isRunning: false,
  isErrored: false,
  isInterrupted: false,
  ...over,
});

describe("isToolWrapper", () => {
  test("hides a REPL call that only calls AskUserQuestion", () => {
    const c = repl('await tools.AskUserQuestion({questions:[{question:"Gate is built?", options: []}]})');
    expect(isToolWrapper(c)).toBe(true);
    expect(isQuiet(c)).toBe(true);
  });

  test("hides a REPL call that only calls an overbridge MCP tool", () => {
    expect(isQuiet(repl("await tools.mcp__overbridge__start({repo: 'x', id: 1})"))).toBe(true);
    expect(isQuiet(repl("const [a, b] = await Promise.all([tools.mcp__overbridge__status({}), tools.mcp__overbridge__gh({})]); ({a, b})"))).toBe(true);
  });

  test("a failed wrapper keeps its Run row", () => {
    expect(isQuiet(repl("await tools.mcp__overbridge__start({})", { isErrored: true }))).toBe(false);
  });

  test("keeps the Run row for plain JS", () => {
    expect(isQuiet(repl("const x = [1, 2].map(n => n * 2); x"))).toBe(false);
    expect(isQuiet(repl("tools.list().filter(n => n.startsWith('a'))"))).toBe(false);
  });

  test("keeps the Run row when the script also shells out or touches files", () => {
    expect(isQuiet(repl("await tools.Skill({skill: 'a'}); await $`ls`"))).toBe(false);
    expect(isQuiet(repl("const t = await file('a.ts').text(); await tools.Grep({pattern: t})"))).toBe(false);
    expect(isQuiet(repl("await write('a.ts', 'x'); await tools.mcp__overbridge__pr({})"))).toBe(false);
  });

  test("a shell or file call inside a string does not count as work", () => {
    expect(isQuiet(repl("await tools.AskUserQuestion({questions:[{question:'run $`ls` and file(x)?'}]})"))).toBe(true);
  });

  test("never hides a non-REPL tool", () => {
    expect(isToolWrapper({ ...repl("tools.Read({})"), tool: ToolName.Bash })).toBe(false);
  });
});
