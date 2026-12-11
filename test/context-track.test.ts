import { describe, expect, test } from "bun:test";
import { parseContext } from "../src/context-track";
import { contextView, contextLines, contextByCheck, tokenText } from "../src/context-stats";
import type { HistoryRecord } from "../src/history";
import type { JsonObject } from "../src/json";

const asst = (id: string, ctx: number, out: number, tools: [string, string][] = []) =>
  JSON.stringify({ type: "assistant", message: { id, model: "m", usage: { input_tokens: 1, cache_creation_input_tokens: 0, cache_read_input_tokens: ctx - 1, output_tokens: out }, content: tools.map(([toolId, name]) => ({ type: "tool_use", id: toolId, name })) } }) + "\n";

const results = (sizes: Record<string, number>) => JSON.stringify({ type: "user", message: { content: Object.entries(sizes).map(([id, n]) => ({ type: "tool_result", tool_use_id: id, content: "x".repeat(n) })) } }) + "\n";

const prompt = () => JSON.stringify({ type: "user", message: { content: "hi" } }) + "\n";

const att = (attachment: JsonObject) => JSON.stringify({ type: "attachment", attachment }) + "\n";

describe("parseContext", () => {
  test("a call's before and after are the sizes of the calls around it, added is the growth less the model's output", () => {
    const t = parseContext(asst("a", 1000, 50, [["t1", "Bash"]]) + results({ t1: 700 }) + asst("b", 1600, 20), { prev: 900 });

    expect(t).toEqual({ start: 900, end: 1620, added: 720, calls: [{ id: "t1", tool: "Bash", before: 1000, after: 1600, added: 550 }], loads: [] });
  });

  test("parallel calls share the growth by result size; a streamed message counts once with all its calls", () => {
    const t = parseContext(asst("a", 1000, 0, [["t1", "Read"]]) + asst("a", 1000, 100, [["t1", "Read"], ["t2", "Bash"]]) + results({ t1: 300, t2: 100 }) + asst("b", 1500, 0));

    expect(t?.calls.map((c) => [c.id, c.before, c.after, c.added])).toEqual([["t1", 1000, 1500, 300], ["t2", 1000, 1500, 100]]);
    expect(t?.start).toBeUndefined();
  });

  test("a call with no call after it has no after or added; subagent and synthetic lines are ignored", () => {
    const side = JSON.stringify({ type: "assistant", isSidechain: true, message: { id: "s", model: "m", usage: { input_tokens: 9000 }, content: [] } }) + "\n";
    const t = parseContext(asst("a", 1000, 10, [["t1", "Bash"]]) + side);

    expect(t?.calls).toEqual([{ id: "t1", tool: "Bash", before: 1000 }]);
    expect(t?.end).toBe(1010);
    expect(parseContext(prompt())).toBeUndefined();
  });

  test("a nested memory arrives beside the read that opened the folder: its tokens leave the call's added and are named by source", () => {
    const body = "r".repeat(3500);
    const nested = att({ type: "nested_memory", path: "/home/me/ws/app/.claude/rules/style.md", content: { type: "Project", content: body } });
    const t = parseContext(asst("a", 1000, 0, [["t1", "Bash"], ["t2", "Read"]]) + results({ t1: 100, t2: 100 }) + nested + asst("b", 3000, 0), { home: "/home/me" });

    expect(t?.loads).toEqual([{ kind: "nested", src: "~/ws/app/.claude/rules/style.md", tokens: 1000, call: "t2" }]);
    expect(t?.calls.map((c) => c.added)).toEqual([500, 500]);
  });

  test("startup instructions and the skill list are loads with no call; an attachment before any result is the turn's own", () => {
    const t = parseContext(
      att({ type: "instructions", files: [{ path: "/home/me/.claude/CLAUDE.md", type: "User", content: "a".repeat(350) }, { path: "/work/CLAUDE.md", type: "Project", content: "b".repeat(700) }] }) + att({ type: "skill_listing", content: "s".repeat(3500) }) + asst("a", 500, 5),
      { home: "/home/me" },
    );

    expect(t?.loads).toEqual([
      { kind: "memory", src: "~/.claude/CLAUDE.md", tokens: 100 },
      { kind: "memory", src: "/work/CLAUDE.md", tokens: 200 },
      { kind: "skills", src: "skill listing", tokens: 1000 },
    ]);
  });

  test("an attachment before any result is no call's growth, and growth never goes below zero", () => {
    const early = att({ type: "skill_listing", content: "s".repeat(3500) });
    const t = parseContext(asst("a", 1000, 0, [["t1", "Bash"]]) + early + results({ t1: 100 }) + asst("b", 2000, 0) + asst("c", 1500, 0, [["t2", "Bash"]]) + asst("d", 1400, 0), { prev: 2000 });

    expect(t?.calls.map((c) => [c.id, c.added])).toEqual([["t1", 0], ["t2", 0]]);
    expect(t?.loads).toEqual([{ kind: "skills", src: "skill listing", tokens: 1000 }]);
    expect(t?.added).toBe(-600);
  });

  test("a call the REPL bookkeeping line carries joins the message before it", () => {
    const repl = JSON.stringify({ type: "assistant", message: { id: "x", model: "m", usage: { input_tokens: 0, output_tokens: 0 }, content: [{ type: "tool_use", id: "repl_1", name: "REPL" }] } }) + "\n";
    const t = parseContext(asst("a", 1000, 0) + repl + results({ repl_1: 350 }) + asst("b", 1100, 0));

    expect(t?.calls).toEqual([{ id: "repl_1", tool: "REPL", before: 1000, after: 1100, added: 100 }]);
  });
});

describe("context views", () => {
  const records: HistoryRecord[] = [
    { kind: "claude", at: 10, event: "PreToolUse", tool: "Bash", id: "t1", label: "bun test", pattern: "bun test" },
    { kind: "claude", at: 20, event: "PostToolUse", tool: "Bash", id: "t1" },
    { kind: "check", at: 18, repo: "r", command: "bun test", cls: "test", queuedMs: 0, runMs: 5, exit: 0 },
    { kind: "context", at: 30, end: 2000, start: 1000, added: 1000, calls: [{ id: "t1", tool: "Bash", before: 1000, after: 1900, added: 800 }], loads: [{ kind: "nested", src: "~/a/CLAUDE.md", tokens: 100, call: "t1" }] },
  ];

  test("a check run takes the context of the Bash call that held it", () => {
    expect(contextByCheck("w", records).get(18)).toMatchObject({ id: "t1", added: 800 });
  });

  test("history --by context ranks tools and load sources", () => {
    expect(contextLines(contextView([{ ws: "w", records }])).join("\n")).toBe(
      [
        "turns: 1, peak context 2.0k, growth per turn mean 1.0k, largest 1.0k",
        "",
        "added by tool call (estimated):",
        "  bun test                                         1×     800 total     800 mean     800 max",
        "",
        "loaded by source (estimated from the text):",
        "  nested   ~/a/CLAUDE.md                                                   1×     100",
      ].join("\n"),
    );
  });

  test("token text", () => {
    expect([850, 3400, 12_300, 1_250_000, undefined].map(tokenText)).toEqual(["850", "3.4k", "12k", "1.3M", "-"]);
  });
});
