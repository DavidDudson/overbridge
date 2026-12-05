import { describe, expect, test } from "bun:test";
import { CALL_OPEN_MAX_MS, CallTool, recentCalls, renderCalls, callTotals } from "../src/recent-calls";
import { claudeRecord, type HistoryRecord, type HistoryStore } from "../src/history";

// eslint-disable-next-line no-control-regex -- stripping colour codes is the point
const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const storeOf = (byWs: Record<string, HistoryRecord[]>): HistoryStore => ({
  append: () => {},
  read: (ws, since = 0) => (byWs[ws] ?? []).filter((r) => r.at >= since),
  workspaces: () => Object.keys(byWs),
});

const ev = (at: number, event: "PreToolUse" | "PostToolUse" | "PostToolUseFailure", tool: string, id: string, label?: string): HistoryRecord => {
  const record: HistoryRecord = { kind: "claude", at, event, tool, id };

  if (label) record.label = label;

  return record;
};

describe("recentCalls", () => {
  const store = storeOf({
    one: [ev(1_000, "PreToolUse", "Bash", "a", "git status"), ev(1_500, "PostToolUse", "Bash", "a"), ev(2_000, "PreToolUse", "REPL", "r", "read files"), ev(2_400, "PostToolUse", "REPL", "r")],
    two: [ev(3_000, "PreToolUse", "Bash", "b", "bun test"), ev(3_200, "PostToolUseFailure", "Bash", "b"), ev(4_000, "PreToolUse", "Bash", "c", "sleep")],
  });

  test("pairs each call, filters by tool, newest first, and drops stale open calls", () => {
    const calls = recentCalls(store, CallTool.Bash, 0, 5_000);
    expect(calls.map((c) => [c.id, c.end, c.failed])).toEqual([["c", undefined, false], ["b", 3_200, true], ["a", 1_500, false]]);
    expect(recentCalls(store, CallTool.Repl, 0, 5_000).map((c) => c.label)).toEqual(["read files"]);
    expect(recentCalls(store, CallTool.Bash, 0, 5_000, 1)).toHaveLength(1);
    expect(recentCalls(store, CallTool.All, 0, 5_000).map((c) => c.tool)).toEqual(["Bash", "Bash", "REPL", "Bash"]);
    const all = renderCalls(recentCalls(store, CallTool.All, 0, 5_000), CallTool.All, { selected: 0, offset: 0, height: 9, width: 110, message: "", now: 6_000 }).map(strip).join("\n");
    expect(all).toContain("REPL");
    expect(all).toContain("Recent tool calls");
    expect(recentCalls(store, CallTool.Bash, 0, 10_000_000).map((c) => c.id)).toEqual(["b", "a"]);
  });

  test("renders rows with result, totals and the empty state", () => {
    const calls = recentCalls(store, CallTool.Bash, 0, 5_000);
    const text = renderCalls(calls, CallTool.Bash, { selected: 0, offset: 0, height: 9, width: 100, message: "", now: 6_000 }).map(strip).join("\n");
    expect(text).toContain("Recent Bash calls");
    expect(text).toContain("▶ running");
    expect(text).toContain("✗ failed");
    expect(text).toContain("bun test");
    expect(callTotals(calls)).toBe("3 calls · 1 failed · took 1s");
    expect(renderCalls([], CallTool.Repl, { selected: 0, offset: 0, height: 6, width: 80, message: "", now: 0 }).map(strip).join("\n")).toContain("no REPL calls");
  });
});

describe("history stores no REPL text", () => {
  test("a REPL or Agent call keeps neither its code nor its description", () => {
    const r = claudeRecord({ hook_event_name: "PreToolUse", tool_name: "REPL", tool_use_id: "x", tool_input: { code: "await $`rm -rf /`", description: "Read the files" } }, 1);
    expect(r).not.toHaveProperty("label");
    expect(JSON.stringify(r)).not.toContain("rm -rf");
    expect(claudeRecord({ hook_event_name: "PreToolUse", tool_name: "Agent", tool_use_id: "y", tool_input: { description: "x" } }, 1)).not.toHaveProperty("label");
  });
});

describe("open calls", () => {
  const open = (extra: HistoryRecord[]) => storeOf({ w: [ev(1_000, "PreToolUse", "Bash", "a", "git status"), ...extra] });
  const ids = (s: HistoryStore, now: number) => recentCalls(s, CallTool.Bash, 0, now).map((c) => c.id);

  test("show while young, hide at the cutoff and after the turn ends", () => {
    expect(ids(open([]), 1_000 + CALL_OPEN_MAX_MS - 1)).toEqual(["a"]);
    expect(ids(open([]), 1_000 + CALL_OPEN_MAX_MS)).toEqual([]);
    expect(ids(open([{ kind: "claude", at: 1_500, event: "Stop" }]), 2_000)).toEqual([]);
  });

  test("a result with no start is skipped", () => {
    expect(ids(storeOf({ w: [ev(1_000, "PostToolUse", "Bash", "z")] }), 2_000)).toEqual([]);
  });
});
