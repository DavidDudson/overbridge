import { describe, expect, test } from "bun:test";
import { blockedCalls, blockedLines, blockedTallies } from "../src/blocked-stats";
import type { CheckRecord, ClaudeRecord, HistoryRecord } from "../src/history";

let n = 0;

const bash = (start: number, end: number, label: string, pattern?: string): HistoryRecord[] => {
  const id = `b${n++}`;
  const pre: ClaudeRecord = { kind: "claude", at: start, event: "PreToolUse", tool: "Bash", id, label };

  if (pattern) pre.pattern = pattern;

  return [pre, { kind: "claude", at: end, event: "PostToolUse", tool: "Bash", id }];
};

const check = (at: number, queuedMs: number): CheckRecord => ({ kind: "check", at, repo: "r", command: "vitest run", cls: "test", queuedMs, runMs: 1000, exit: 0 });

describe("blockedCalls", () => {
  test("a check call's queue wait comes from the check record that ended inside it, capped at the call", () => {
    const calls = blockedCalls("w", [{ kind: "claude", at: 0, event: "UserPromptSubmit" }, ...bash(1_000, 21_000, "overbridge check"), check(20_900, 15_000), check(99_000, 5_000)]);

    expect(calls).toMatchObject([{ label: "overbridge check", ms: 20_000, queueMs: 15_000, ciMs: 0, userMs: 0 }]);
  });

  test("ci wait and watch calls are CI's whole time; a plain call that never waited is left out", () => {
    const calls = blockedCalls("w", [...bash(0, 60_000, "overbridge ci", "overbridge ci wait P --pr N"), ...bash(61_000, 62_000, "git status", "git status")]);

    expect(calls.map((c) => [c.label, c.ciMs])).toEqual([["overbridge ci", 60_000]]);
  });

  test("a permission prompt raised during a call is the user's time, not the call's", () => {
    const records: HistoryRecord[] = [
      { kind: "claude", at: 0, event: "UserPromptSubmit" },
      { kind: "claude", at: 1_000, event: "PreToolUse", tool: "Bash", id: "p1", label: "rm" },
      { kind: "claude", at: 2_000, event: "Notification", ntype: "permission_prompt" },
      { kind: "claude", at: 12_000, event: "PostToolUse", tool: "Bash", id: "p1" },
      { kind: "claude", at: 13_000, event: "Stop" },
    ];

    expect(blockedCalls("w", records)).toMatchObject([{ label: "rm", ms: 11_000, userMs: 10_000 }]);
  });
});

describe("blockedTallies", () => {
  test("totals each kind, largest first, and the text says when nothing waited", () => {
    const tallies = blockedTallies([
      { ws: "w", id: "1", label: "a", ms: 10_000, queueMs: 4_000, ciMs: 0, userMs: 0 },
      { ws: "w", id: "2", label: "b", ms: 30_000, queueMs: 0, ciMs: 30_000, userMs: 0 },
    ]);

    expect(tallies.map((t) => [t.blocker, t.calls, t.blockedMs])).toEqual([["ci", 1, 30_000], ["queue", 1, 4_000]]);
    expect(blockedLines([]).join("\n")).toContain("none");
  });
});
