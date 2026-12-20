import { describe, expect, test } from "bun:test";
import { summarize, type HistoryRecord } from "../src/history";
import type { WorkspaceSummary } from "../src/history-report";
import { checksModeOf, ranked, renderPerf } from "../src/perf-run";
import { ChecksMode } from "../src/checks";
import { orchestrationTab } from "../src/orchestration";
import { PERF_KEY, PERF_TAB } from "../src/sidebar-keys";
import { emptyTokens } from "../src/usage";

const strip = (s: string) => s.replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, "");
const rec = (at: number, event: "UserPromptSubmit" | "Stop"): HistoryRecord => ({ kind: "claude", at, event });

const ws = (name: string, turnMs: number, checks: HistoryRecord[] = []): WorkspaceSummary => ({
  ws: name,
  summary: summarize([rec(0, "UserPromptSubmit"), rec(turnMs, "Stop"), ...checks]),
});

const check: HistoryRecord = { kind: "check", at: 5, repo: "r", command: "bun test", cls: "test", queuedMs: 0, runMs: 90_000, exit: 1 };

describe("perf tab", () => {
  test("is an orchestration tab running the perf pane, reached by `p`", () => {
    expect(orchestrationTab("@perf")).toMatchObject({ pane: "perf" });
    expect(PERF_KEY).toBe("p");
    expect(PERF_TAB).toBe("@perf");
  });

  test("ranks the busiest workspace first, then by name", () => {
    expect(ranked([ws("b", 10), ws("a", 10), ws("c", 5000)]).map((r) => r.ws)).toEqual(["c", "a", "b"]);
  });

  test("renders a row per workspace, the selection's checks, and fits the frame", () => {
    const rows = renderPerf([ws("alpha", 120_000, [check]), ws("beta", 1000)], 0, { offset: 0, height: 20, width: 100, windowLabel: "24h" }).map(strip);
    expect(rows[0]).toContain("Stats · 24h");
    expect(rows.some((r) => r.includes("alpha") && r.includes("2m00s"))).toBe(true);
    expect(rows.some((r) => r.includes("checks") && r.includes("test 1× 1m30s") && r.includes("(1 failed)"))).toBe(true);
    expect(rows.at(-1)).toContain("2 workspaces");
    expect(rows.length).toBe(20);
  });

  test("shows the selection's blocked and idle time, calls per turn and tokens", () => {
    const records: HistoryRecord[] = [
      rec(0, "UserPromptSubmit"),
      { kind: "claude", at: 1000, event: "PreToolUse", tool: "AskUserQuestion", id: "q" },
      { kind: "claude", at: 11_000, event: "PostToolUse", tool: "AskUserQuestion", id: "q" },
      rec(20_000, "Stop"),
      { kind: "usage", at: 20_000, ...emptyTokens(), input: 10, output: 20, cacheRead: 90, calls: 1, models: { m: 1 }, lastContext: 100, peakContext: 100, sidechainCalls: 0 },
      rec(50_000, "UserPromptSubmit"),
      rec(60_000, "Stop"),
    ];

    const rows = renderPerf([{ ws: "alpha", summary: summarize(records) }], 0, { offset: 0, height: 20, width: 140, windowLabel: "all" }).map(strip);
    const waits = rows.find((r) => r.includes("waits"))!;
    const tokens = rows.find((r) => r.includes("tokens"))!;

    expect(waits).toContain("blocked 10s");
    expect(waits).toContain("questions 10s 1×");
    expect(waits).toContain("idle 30s");
    expect(tokens).toContain("hit 90.0%");
    expect(tokens).toContain("context 100 mean, 100 peak");
    expect(rows.length).toBe(20);
  });

  test("says so when there is no history", () => {
    expect(renderPerf([], 0, { offset: 0, height: 12, width: 80, windowLabel: "1h" }).map(strip).join("\n")).toContain("no history yet");
  });

  test("scrolls to the offset", () => {
    const list = Array.from({ length: 10 }, (_, i) => ws(`w${i}`, 1000 - i));
    const text = renderPerf(list, 7, { offset: 6, height: 12, width: 80, windowLabel: "all" }).map(strip).join("\n");
    expect(text).toContain("w7");
    expect(text).not.toContain("w0");
  });
});

describe("checksModeOf", () => {
  test("the check views show the queue and the recent runs; the history views show neither", () => {
    expect(checksModeOf("checks")).toBe(ChecksMode.Queue);
    expect(checksModeOf("check runs")).toBe(ChecksMode.Recent);
    expect(checksModeOf("bash calls")).toBe(ChecksMode.BashCalls);
    expect(checksModeOf("repl calls")).toBe(ChecksMode.ReplCalls);
    expect(checksModeOf("tool calls")).toBe(ChecksMode.ToolCalls);
    expect(checksModeOf("dashboard")).toBeUndefined();
  });
});
