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

const prompt = (at: number): HistoryRecord => ({ kind: "claude", at, event: "UserPromptSubmit" });

const stop = (at: number): HistoryRecord => ({ kind: "claude", at, event: "Stop" });

const notify = (at: number): HistoryRecord => ({ kind: "claude", at, event: "Notification", ntype: "permission_prompt" });

describe("blockedCalls", () => {
  test("a check call's queue wait comes from the check record that ended inside it", () => {
    const calls = blockedCalls("w", [prompt(0), ...bash(1_000, 21_000, "overbridge check"), check(20_900, 15_000), check(99_000, 5_000)]);

    expect(calls).toMatchObject([{ label: "overbridge check", ms: 20_000, queueMs: 15_000, ciMs: 0, userMs: 0 }]);
  });

  test("a queue wait longer than the call is cut to the call", () => {
    const calls = blockedCalls("w", [prompt(0), ...bash(1_000, 3_000, "overbridge check"), check(2_900, 15_000)]);

    expect(calls[0]).toMatchObject({ ms: 2_000, queueMs: 2_000 });
  });

  test("two overlapping check calls do not both claim one check record", () => {
    const calls = blockedCalls("w", [prompt(0), ...bash(0, 20_000, "overbridge check"), ...bash(1_000, 21_000, "overbridge check"), check(19_000, 15_000)]);

    expect(calls.map((c) => c.queueMs)).toEqual([15_000]);
  });

  test("ci wait, --watch and run watch calls are CI's whole time; a plain call that never waited is left out", () => {
    const calls = blockedCalls("w", [
      ...bash(0, 60_000, "overbridge ci", "overbridge ci wait P --pr N"),
      ...bash(61_000, 71_000, "gh pr checks", "gh pr checks --watch"),
      ...bash(72_000, 73_000, "gh run", "gh run watch N"),
      ...bash(74_000, 75_000, "git status", "git status"),
    ]);

    expect(calls.map((c) => [c.label, c.ciMs])).toEqual([["overbridge ci", 60_000], ["gh pr checks", 10_000], ["gh run", 1_000]]);
  });

  test("a permission prompt raised during a call is the user's time, and a ci wait does not count that time twice", () => {
    const records = [prompt(0), ...bash(1_000, 12_000, "rm"), notify(2_000), stop(13_000)];

    expect(blockedCalls("w", records)).toMatchObject([{ label: "rm", ms: 11_000, userMs: 10_000 }]);

    const ci = [prompt(0), ...bash(1_000, 61_000, "overbridge ci", "overbridge ci wait P"), notify(11_000), stop(62_000)];

    expect(blockedCalls("w", ci)[0]).toMatchObject({ ms: 60_000, userMs: 50_000, ciMs: 10_000 });
  });

  test("a question wait is the user's whole call", () => {
    const records: HistoryRecord[] = [
      prompt(0),
      { kind: "claude", at: 1_000, event: "PreToolUse", tool: "AskUserQuestion", id: "q" },
      { kind: "claude", at: 9_000, event: "PostToolUse", tool: "AskUserQuestion", id: "q" },
      ...bash(2_000, 8_000, "sleep"),
      stop(10_000),
    ];

    expect(blockedCalls("w", records)).toMatchObject([{ label: "sleep", userMs: 6_000 }]);
  });
});

describe("blockedTallies", () => {
  test("totals each kind, largest first, with the calls' time and percentiles", () => {
    const tallies = blockedTallies([
      { ws: "w", id: "1", label: "a", ms: 10_000, queueMs: 4_000, ciMs: 0, userMs: 0 },
      { ws: "w", id: "2", label: "b", ms: 30_000, queueMs: 0, ciMs: 30_000, userMs: 0 },
      { ws: "w", id: "3", label: "c", ms: 20_000, queueMs: 8_000, ciMs: 0, userMs: 0 },
      { ws: "w", id: "4", label: "d", ms: 5_000, queueMs: 2_000, ciMs: 0, userMs: 0 },
    ]);

    expect(tallies[0]).toMatchObject({ blocker: "ci", calls: 1, blockedMs: 30_000, callMs: 30_000 });
    expect(tallies[1]).toMatchObject({ blocker: "queue", calls: 3, blockedMs: 14_000, callMs: 35_000, p50: 4_000, p95: 8_000 });
  });

  test("the text says when nothing waited", () => {
    expect(blockedLines([]).join("\n")).toContain("none");
  });
});
