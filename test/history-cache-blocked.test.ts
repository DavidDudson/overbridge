import { describe, expect, test } from "bun:test";
import { historyReport } from "../src/history-cli";
import type { CheckRecord, HistoryRecord, HistoryStore } from "../src/history";

const nxRun: CheckRecord = { kind: "check", at: 5_000, repo: "r", command: "nx run-many", cls: "test", queuedMs: 3_000, runMs: 1_000, exit: 0, nx: { hit: 2, miss: 1, replay: 0, startupMs: 200 } };

const records: HistoryRecord[] = [
  { kind: "claude", at: 0, event: "UserPromptSubmit" },
  { kind: "claude", at: 1_000, event: "PreToolUse", tool: "Bash", id: "c", label: "overbridge check" },
  { kind: "claude", at: 6_000, event: "PostToolUse", tool: "Bash", id: "c" },
  nxRun,
];

const store: HistoryStore = { append: () => undefined, read: () => records, workspaces: () => ["w"] };

const run = (by: string, json: boolean) => historyReport({ by, idle: false, json }, store, {}, 10_000);

describe("historyReport cache and blocked", () => {
  test("--by cache lists the Nx runs, as text and as JSON", () => {
    expect(run("cache", false)).toContain("nx run-many");
    expect(JSON.parse(run("cache", true))).toMatchObject([{ command: "nx run-many", runs: 1, hit: 2, miss: 1 }]);
  });

  test("--by blocked lists the queue wait of the check call, as text and as JSON", () => {
    expect(run("blocked", false)).toContain("queue");
    expect(JSON.parse(run("blocked", true))).toMatchObject([{ blocker: "queue", calls: 1, blockedMs: 3_000 }]);
  });
});
