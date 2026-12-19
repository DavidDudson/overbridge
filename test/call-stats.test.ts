import { describe, expect, test } from "bun:test";
import { callRows } from "../src/call-stats";
import type { ClaudeRecord, HistoryRecord } from "../src/history";

let n = 0;

/** What the PostToolUse hook added to a call, and whether it failed. */
interface Result {
  post?: Partial<ClaudeRecord>;
  failed?: boolean;
}

/** A finished call: its start, its end, and what the hook added. */
function call(tool: string, start: number, end: number, pre: Partial<ClaudeRecord> = {}, { post = {}, failed = false }: Result = {}): HistoryRecord[] {
  const id = `t${n++}`;

  return [
    { kind: "claude", at: start, event: "PreToolUse", tool, id, ...pre },
    { kind: "claude", at: end, event: failed ? "PostToolUseFailure" : "PostToolUse", tool, id, ...post },
  ];
}

const prompt = (at: number): HistoryRecord => ({ kind: "claude", at, event: "UserPromptSubmit" });

const bash = (start: number, end: number, label: string, pattern?: string, result: Result = {}) => {
  const pre: Partial<ClaudeRecord> = { label };

  if (pattern) pre.pattern = pattern;

  return call("Bash", start, end, pre, result);
};

describe("gateTallies", () => {
});

describe("callRows", () => {
  test("pairs a start with its end and carries the fields", () => {
    const rows = callRows("w", bash(0, 500, "rg", "rg -n S P", { post: { out: 120, lines: 4 } }));

    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ ws: "w", tool: "Bash", label: "rg", pattern: "rg -n S P", start: 0, end: 500, failed: false, out: 120, lines: 4 });
  });

  test("a call still running or an end with no start is left out", () => {
    const records: HistoryRecord[] = [
      { kind: "claude", at: 1, event: "PreToolUse", tool: "Bash", id: "open" },
      { kind: "claude", at: 2, event: "PostToolUse", tool: "Bash", id: "orphan" },
    ];

    expect(callRows("w", records)).toEqual([]);
  });

  test("a Bash call inside a REPL call's span is its child", () => {
    const records = [...call("REPL", 0, 10_000), ...bash(1000, 2000, "rg"), ...bash(3000, 4000, "gh"), ...bash(11_000, 12_000, "git")];
    const rows = callRows("w", records);
    const repl = rows.find((r) => r.tool === "REPL")!;

    expect(rows.filter((r) => r.repl === repl.id).map((r) => r.label)).toEqual(["rg", "gh"]);
    expect(rows.find((r) => r.label === "git")!.repl).toBeUndefined();
  });

  test("a prompt starts a new turn", () => {
    const rows = callRows("w", [...bash(0, 1, "a"), prompt(5), ...bash(6, 7, "b")]);

    expect(rows.map((r) => r.turn)).toEqual([0, 1]);
  });
});





describe("callLines", () => {
});