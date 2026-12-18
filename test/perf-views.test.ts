import { describe, expect, test } from "bun:test";
import { bashLabel, claudeRecord, type ClaudeRecord, type HistoryRecord, summarize } from "../src/history";
import { commandRows, formatTokens, mergeSummaries } from "../src/history-report";
import { emptyTokens } from "../src/usage";
import { COMMAND_DEFAULT, dashboardLines, listCommands, nextView, renderCommands, renderDashboard, VIEWS } from "../src/perf-views";

const strip = (s: string) => s.replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, "");

const callEnding =
  (end: "PostToolUse" | "PostToolUseFailure") =>
  (at: number, ms: number, id: string, tool: string, extra: Partial<ClaudeRecord> = {}): HistoryRecord[] => [
    { kind: "claude", at, event: "PreToolUse", tool, id, ...extra },
    { kind: "claude", at: at + ms, event: end, tool, id },
  ];

const call = callEnding("PostToolUse");
const failedCall = callEnding("PostToolUseFailure");

const records: HistoryRecord[] = [
  { kind: "claude", at: 0, event: "SessionStart" },
  { kind: "claude", at: 1, event: "UserPromptSubmit" },
  ...call(10, 5000, "a", "Bash", { cls: "test", label: "bun test" }),
  ...call(6000, 100, "b", "Bash", { cls: "git", label: "git status" }),
  ...failedCall(7000, 4000, "c", "Bash", { cls: "test", label: "bun test" }),
  ...call(12000, 10, "d", "Skill", { label: "overbridge:ship-pr" }),
  { kind: "claude", at: 20_000, event: "Stop" },
  { kind: "check", at: 30, repo: "r", command: "just check", group: "check", cls: "test", queuedMs: 100, runMs: 60_000, exit: 0 },
];

describe("dashboard tokens and waits", () => {
  const s = summarize([
    { kind: "claude", at: 0, event: "UserPromptSubmit" },
    { kind: "claude", at: 1000, event: "PreToolUse", tool: "AskUserQuestion", id: "q" },
    { kind: "claude", at: 5000, event: "PostToolUse", tool: "AskUserQuestion", id: "q" },
    { kind: "claude", at: 6000, event: "Stop" },
    { kind: "usage", at: 6000, ...emptyTokens(), input: 5, output: 7, cacheCreate: 10, cacheRead: 85, calls: 2, models: { m: 2 }, lastContext: 100, peakContext: 120, sidechainCalls: 0 },
  ]);

  const text = dashboardLines(s, 1, []).map(strip).join("\n");

  test("splits blocked on the user from idle and lists the tokens", () => {
    expect(text).toContain("question");
    expect(text).toContain("blocked on the user");
    expect(text).toContain("Tokens");
    expect(text).toContain("hit rate 85.0%");
    expect(text).toContain("peak 120");
  });
});

test.each([
  [812, "812"],
  [9999, "9999"],
  [10_000, "10.0k"],
  [999_999, "1000.0k"],
  [1e6, "1.0M"],
])("formatTokens(%d) is %s", (n, text) => expect(formatTokens(n)).toBe(text));

describe("history labels", () => {
  test("a Bash call keeps its leading words, a Skill call its name, never arguments", () => {
    const b = claudeRecord({ hook_event_name: "PreToolUse", tool_name: "Bash", tool_use_id: "x", tool_input: { command: "curl -H 'Authorization: s3' https://h" } }, 1);
    expect(b?.label).toBe("curl");
    expect(JSON.stringify(b)).not.toContain("s3");
    expect(claudeRecord({ hook_event_name: "PreToolUse", tool_name: "Skill", tool_use_id: "y", tool_input: { skill: "ship-pr" } }, 1)?.label).toBe("ship-pr");
  });

  test.each([
    ["bun test --secret=hunter2", "bun test"],
    ["just --justfile ci.just check", "just check"],
    ["git status | head", "git status"],
    ["cd /repo/acme && bun run lint", "bun lint"],
    ["echo sk-live-123 > x", "echo"],
    ["mysql hunter2 db", "mysql"],
    ["vault login s.AbCdEf123", "vault"],
    ["ssh dave@10.0.0.5 ls", "ssh"],
    ["./scripts/deploy prodpw", "deploy"],
    ["API_TOKEN=x cargo build --release", "cargo build"],
    ["git hunter2=1", "git"],
    ["set -o pipefail; overbridge check app -- nx test foo | tail", "overbridge check"],
    ["for pr in 1 2; do gh pr view $pr; done", "gh pr"],
    ["for pr in 1 2\ndo\n  sleep 30\ndone", "sleep"],
    ["export A=1 && just check", "just check"],
    ["bash -c 'set -o pipefail; overbridge check app -- just lint | tail -5'", "bash -c overbridge check"],
    ["cd /r && sh -c \"sed -n 1,5p a.ts\"", "sh -c sed"],
    ["bash -c 'echo hi'", "bash -c echo"],
    ["bash script.sh", "bash"],
    ["bash -c 'a' ; bash -c 'b'", "bash"],
    ["bash -c \"bash -c 'git status'\"", "bash -c bash -c git status"],
    ["bash -c 'unterminated", "bash"],
    ["", ""],
  ])("bashLabel(%s) is %s", (command, label) => expect(bashLabel(command)).toBe(label));

  test("a blank command has no label, a long skill name is cut", () => {
    expect(claudeRecord({ hook_event_name: "PreToolUse", tool_name: "Bash", tool_use_id: "z", tool_input: { command: "  " } }, 1)).not.toHaveProperty("label");
    expect(claudeRecord({ hook_event_name: "PreToolUse", tool_name: "Skill", tool_use_id: "z", tool_input: { skill: "s".repeat(200) } }, 1)?.label).toHaveLength(80);
  });

  test("a Bash call recorded before labels existed is tallied as its class", () => {
    const s = summarize([{ kind: "claude", at: 1, event: "UserPromptSubmit" }, ...call(10, 100, "o", "Bash", { cls: "git" })]);
    expect(s.commands["(git)"]).toMatchObject({ count: 1, cls: "git" });
  });

  test("summarize tallies commands, skills and sessions", () => {
    const s = summarize(records);
    expect(s.sessions).toBe(1);
    expect(s.commands["bun test"]).toMatchObject({ count: 2, ms: 9000, maxMs: 5000, failed: 1, cls: "test" });
    expect(s.skills["overbridge:ship-pr"]!.count).toBe(1);
  });
});

describe("dashboard and commands", () => {
  const s = summarize(records);

  test("mergeSummaries adds workspaces", () => {
    const m = mergeSummaries([s, s]);
    expect(m.turns).toBe(2);
    expect(m.commands["bun test"]!.count).toBe(4);
    expect(m.commands["bun test"]!.maxMs).toBe(5000);
    expect(m.tools.Bash!.count).toBe(6);
    expect(m.groups.check).toMatchObject({ count: 2, ms: 120_000, queuedMs: 200, maxMs: 60_000, failed: 0, fulls: ["just check"] });
    expect(m.checks.test).toMatchObject({ count: 2, ms: 120_000 });
    expect(m.skills["overbridge:ship-pr"]!.count).toBe(2);
  });

  test("commandRows lists Bash and check commands slowest first", () => {
    const rows = commandRows(s);
    expect(rows.map((r) => `${r.source}:${r.label}`)).toEqual(["check:check", "bash:bun test", "bash:git status"]);
  });

  test("filters by source and sorts", () => {
    const rows = commandRows(s);
    expect(listCommands(rows, "check").map((r) => r.label)).toEqual(["check"]);
    expect(listCommands(rows, "bash", { column: "runs", desc: true })[0]!.label).toBe("bun test");
  });

  test("sorts by worst run and by mean", () => {
    const rows = commandRows(s);
    expect(listCommands(rows, "all", { column: "worst", desc: true })[0]!.label).toBe("check");
    expect(listCommands(rows, "bash", { column: "mean", desc: true })[0]!.label).toBe("bun test");
  });

  test("v cycles dashboard, sessions, usage, machine, commands, denials, procs, then the check queue, its recent runs and the recent Bash and REPL calls", () => {
    expect(VIEWS).toEqual(["dashboard", "sessions", "usage", "machine", "commands", "denials", "human", "errors", "hooks", "timeouts", "mob review", "findings", "procs", "checks", "check runs", "bash calls", "repl calls", "tool calls"]);
    expect(nextView("sessions")).toBe("usage");
    expect(nextView("usage")).toBe("machine");
    expect(nextView("machine")).toBe("commands");
    expect(nextView("commands")).toBe("denials");
    expect(nextView("denials")).toBe("human");
    expect(nextView("human")).toBe("errors");
    expect(nextView("errors")).toBe("hooks");
    expect(nextView("hooks")).toBe("timeouts");
    expect(nextView("timeouts")).toBe("mob review");
    expect(nextView("mob review")).toBe("findings");
    expect(nextView("findings")).toBe("procs");
    expect(nextView("procs")).toBe("checks");
    expect(nextView("check runs")).toBe("bash calls");
    expect(nextView("bash calls")).toBe("repl calls");
    expect(nextView("repl calls")).toBe("tool calls");
    expect(nextView("tool calls")).toBe("dashboard");
  });

  test("renders both views to the frame height", () => {
    const d = renderDashboard(dashboardLines(s, 1, commandRows(s)), 0, { height: 30, width: 100, windowLabel: "7d" }).map(strip);
    expect(d.length).toBe(30);
    expect(d.join("\n")).toContain("Time in each tool");
    expect(d.join("\n")).toContain("1 session start");
    const c = renderCommands(commandRows(s), { selected: 0, offset: 0 }, { height: 20, width: 110, windowLabel: "7d", sort: COMMAND_DEFAULT }, "all").map(strip);
    expect(c.length).toBe(20);
    expect(c.join("\n")).toContain("bun test");
    expect(renderDashboard(dashboardLines(summarize([]), 0, []), 0, { height: 12, width: 80, windowLabel: "1h" }).map(strip)[1]).toContain("no history yet");
  });
});
