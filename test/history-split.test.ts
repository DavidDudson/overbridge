import { describe, expect, test } from "bun:test";
import { type ClaudeEvent, type ClaudeRecord, foldHistory, type HistoryRecord, mergeSummaries, summarize, type Summary, type UsageRecord } from "../src/history";
import { emptyTokens } from "../src/usage";

const ev = (at: number, event: ClaudeEvent, extra: Partial<ClaudeRecord> = {}): ClaudeRecord => ({ kind: "claude", at, event, ...extra });
const S = 1000;
const pre = (at: number, id: string, tool: string) => ev(at, "PreToolUse", { id, tool });
const post = (at: number, id: string, tool: string, failed = false) => ev(at, failed ? "PostToolUseFailure" : "PostToolUse", { id, tool });
const usage = (at: number, extra: Partial<UsageRecord> = {}): UsageRecord => ({ kind: "usage", at, ...emptyTokens(), models: { m: 1 }, lastContext: 100, peakContext: 150, sidechainCalls: 0, input: 10, output: 5, cacheRead: 90, calls: 1, ...extra });

describe("waiting on the user, split", () => {
  test("a question tool is blocked time, not tool time; Stop to the next prompt is idle", () => {
    const s = summarize([
      ev(0, "UserPromptSubmit"),
      pre(2 * S, "q", "AskUserQuestion"),
      post(12 * S, "q", "AskUserQuestion"),
      ev(20 * S, "Stop"),
      ev(50 * S, "UserPromptSubmit"),
      ev(60 * S, "Stop"),
    ]);

    expect(s).toMatchObject({ turns: 2, questions: 1, questionMs: 10 * S, permissionMs: 0, blockedMs: 10 * S, toolMs: 0, idleMs: 30 * S, userMs: 30 * S, awayMs: 0 });
    expect(s.modelMs).toBe(30 * S - 10 * S);
  });

  test("a permission prompt inside a tool call is blocked time apart from the tool's own", () => {
    const s = summarize([ev(0, "UserPromptSubmit"), pre(1 * S, "a", "Bash"), ev(4 * S, "Notification", { ntype: "permission_prompt" }), post(9 * S, "a", "Bash"), ev(10 * S, "Stop")]);

    expect(s).toMatchObject({ permissions: 1, permissionMs: 5 * S, questionMs: 0, blockedMs: 5 * S, toolMs: 3 * S });
  });

  test("a prompt raised inside a question tool is the question's wait, not a second one", () => {
    const s = summarize([ev(0, "UserPromptSubmit"), pre(1 * S, "q", "AskUserQuestion"), ev(2 * S, "Notification", { ntype: "elicitation_dialog" }), post(9 * S, "q", "AskUserQuestion"), ev(10 * S, "Stop")]);

    expect(s).toMatchObject({ questionMs: 8 * S, permissionMs: 0, permissions: 0, blockedMs: 8 * S });
  });

  test("an idle notification after the turn is nobody's wait, and a long gap is away", () => {
    const s = summarize([ev(0, "UserPromptSubmit"), ev(1 * S, "Stop"), ev(60 * S, "Notification", { ntype: "idle_prompt" }), ev(2 * 3600 * S, "UserPromptSubmit"), ev(2 * 3600 * S + S, "Stop")]);

    expect(s).toMatchObject({ blockedMs: 0, idleMs: 0, awayMs: 2 * 3600 * S - S });
  });

  test("merging adds the new fields and tolerates a summary from before them", () => {
    const a = summarize([ev(0, "UserPromptSubmit"), pre(S, "q", "AskUserQuestion"), post(3 * S, "q", "AskUserQuestion"), ev(4 * S, "Stop")]);
    const { tokens: _t, blockedMs: _b, ...old } = summarize([]);
    // SAFETY: a summary written before blockedMs and tokens existed lacks them; the merge must cope
    const total = mergeSummaries([a, old as Summary]);

    expect(total.questionMs).toBe(2 * S);
    expect(total.blockedMs).toBe(2 * S);
  });
});

describe("notifications", () => {
  test("an idle notice during a tool call is not a permission wait", () => {
    const base: HistoryRecord[] = [
      { kind: "claude", at: 0, event: "UserPromptSubmit" },
      { kind: "claude", at: 1000, event: "PreToolUse", tool: "Bash", id: "a" },
      { kind: "claude", at: 5000, event: "Notification", ntype: "idle_prompt" },
      { kind: "claude", at: 9000, event: "PostToolUse", tool: "Bash", id: "a" },
      { kind: "claude", at: 10_000, event: "Stop" },
    ];

    expect(summarize(base).permissions).toBe(0);
    expect(summarize(base.map((r) => (r.kind === "claude" && r.event === "Notification" ? { ...r, ntype: "permission_prompt" } : r))).permissionMs).toBe(4000);
  });
});

describe("turns", () => {
  const records = [
    ev(0, "SessionStart", { session: "s1" }),
    ev(1 * S, "UserPromptSubmit", { session: "s1" }),
    pre(2 * S, "a", "Read"),
    post(3 * S, "a", "Read"),
    pre(3 * S, "b", "Bash"),
    post(5 * S, "b", "Bash", true),
    ev(11 * S, "Stop", { session: "s1" }),
    usage(11 * S, { lastContext: 200, peakContext: 300 }),
    ev(21 * S, "UserPromptSubmit", { session: "s1" }),
    ev(23 * S, "Stop", { session: "s1" }),
  ];

  test("counts tool calls per turn and keeps the calls, failures and the gap before each turn", () => {
    const { summary, turns } = foldHistory(records);

    expect(summary).toMatchObject({ turns: 2, toolCalls: 2, maxCallsPerTurn: 2, toolFailures: 1 });
    expect(turns).toHaveLength(2);
    expect(turns[0]).toMatchObject({ index: 1, session: "s1", durationMs: 10 * S, toolMs: 3 * S, workingMs: 7 * S });
    expect(turns[0]!.calls.map((c) => [c.tool, c.failed])).toEqual([["Read", false], ["Bash", true]]);
    expect(turns[0]!.before).toBeUndefined();
    expect(turns[1]!.before).toEqual({ kind: "idle", start: 11 * S, end: 21 * S });
  });

  test("a usage record joins the turn it follows and feeds the token totals", () => {
    const { summary, turns } = foldHistory(records);

    expect(turns[0]!.usage?.lastContext).toBe(200);
    expect(turns[1]!.usage).toBeUndefined();
    expect(summary.tokens).toMatchObject({ turns: 1, input: 10, output: 5, cacheRead: 90, peakContext: 300, contextSum: 200, calls: 1 });
  });

  test("a prompt that interrupts a turn counts it and starts over", () => {
    const { summary, turns } = foldHistory([ev(0, "UserPromptSubmit"), pre(S, "a", "Bash"), ev(2 * S, "UserPromptSubmit"), ev(5 * S, "Stop")]);

    expect(summary.interrupted).toBe(1);
    expect(turns).toHaveLength(1);
    expect(turns[0]!.calls).toEqual([]);
  });
});
