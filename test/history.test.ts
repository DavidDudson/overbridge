import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { appendFileSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { recordHistory } from "../src/agent-hook";
import { bashClass, type ClaudeEvent, classifyCommand, commandLabel, type CommandClass, claudeRecord, type ClaudeRecord, fileStore, type HistoryRecord, summarize } from "../src/history";
import { CheckExit, recordCheck, recordKilled } from "../src/check-queue";
import { WaitCause } from "../src/wait-cause";
import { readLocalFacts } from "../src/progress-facts";
import { duration, summaries, summaryLines } from "../src/history-report";

let dir: string;

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "overbridge-history-"));
});

afterEach(() => rmSync(dir, { recursive: true, force: true }));

const ev = (at: number, event: ClaudeEvent, extra: Partial<ClaudeRecord> = {}): ClaudeRecord => ({ kind: "claude", at, event, ...extra });
const S = 1000;

describe("classifyCommand", () => {
  test.each<[string, CommandClass]>([
    ["bun test test/foo.test.ts", "test"],
    ["just check", "other"],
    ["tsc --noEmit", "typecheck"],
    ["eslint src", "lint"],
    ["nix build .#x", "build"],
    ["git status", "git"],
    ["prettier --write .", "format"],
    ['git commit -m "add tests"', "git"],
    ["gh pr checks", "git"],
    ["bun run lint && bun test", "lint"],
    ["tsc && vite build", "typecheck"],
  ])("%s is %s", (command, cls) => expect(classifyCommand(command)).toBe(cls));
});

describe("bashClass", () => {
  test.each<[string, CommandClass]>([
    ["sed -n 1,20p src/foo.test.ts", "other"],
    ["rg test src", "other"],
    ["python3 - <<'EOF'\nprint('spec')\nEOF", "other"],
    ["ls libs/a/foo.spec.ts", "other"],
    ["cat test/history.test.ts", "other"],
    ["set -o pipefail; overbridge check app -- nx run app:typecheck | tail", "typecheck"],
    ["cd x && bun test", "test"],
    ["python3 -m pytest tests/", "test"],
    ["node --test test/a.test.ts", "test"],
    ["for p in a b\ndo\n  bun test $p\ndone", "test"],
    ["while true; do bun test; done", "test"],
    ["until x; do bun test; done", "test"],
    ["xargs vitest run", "test"],
    ["sed -n 1p x.test.ts | head", "other"],
    ["for p in a b; do gh pr view $p; done", "git"],
  ])("%s is %s", (command, cls) => expect(bashClass(command)).toBe(cls));
});

describe("commandLabel", () => {
  test.each([
    ["bun test test/foo.test.ts --bail", "bun test test/foo.test.ts"],
    ["API_TOKEN=hunter2 bun test --token=hunter2", "bun test"],
    ["just typecheck", "just typecheck"],
    ["curl https://u:pw@host/x", "curl"],
    ["a b c d e f", "a b c d"],
    ["", ""],
  ])("%s -> %s", (command, label) => expect(commandLabel(command)).toBe(label));
});

describe("claudeRecord", () => {
  test("keeps tool name, id and the class of a Bash command, never its text", () => {
    const r = claudeRecord({ hook_event_name: "PreToolUse", tool_name: "Bash", tool_use_id: "t1", tool_input: { command: "bun test --secret=hunter2" } }, 5);
    expect(r).toEqual({ kind: "claude", at: 5, event: "PreToolUse", tool: "Bash", id: "t1", cls: "test", label: "bun test" });
    expect(JSON.stringify(r)).not.toContain("hunter2");
  });
  test("a file tool that names a test path is not a test run", () => {
    const r = claudeRecord({ hook_event_name: "PreToolUse", tool_name: "Bash", tool_use_id: "t2", tool_input: { command: "sed -n 1,20p src/foo.test.ts" } }, 5);
    expect(r).toMatchObject({ cls: "other", label: "sed" });
  });
  test("ignores events that are not recorded", () => {
    expect(claudeRecord({ hook_event_name: "PermissionRequest" })).toBeUndefined();
    expect(claudeRecord({})).toBeUndefined();
  });
});

describe("fileStore", () => {
  test("appends, reads since a time, and lists workspaces", () => {
    const store = fileStore(dir);
    store.append("a", ev(1, "SessionStart"));
    store.append("a", ev(10, "Stop"));
    store.append("@root", ev(3, "Stop"));
    expect(store.read("a").map((r) => r.at)).toEqual([1, 10]);
    expect(store.read("a", 5).map((r) => r.at)).toEqual([10]);
    expect(store.read("missing")).toEqual([]);
    expect(store.workspaces()).toEqual(["@root", "a"]);
  });
  test("skips a torn line", () => {
    const store = fileStore(dir);
    store.append("a", ev(1, "Stop"));
    appendFileSync(join(dir, "a.jsonl"), '{"kind":"cla\n');
    store.append("a", ev(2, "Stop"));
    expect(store.read("a")).toHaveLength(2);
  });
  test("cuts a file past its cap to the newest half", () => {
    const store = fileStore(dir, 300);

    for (let i = 0; i < 20; i++) store.append("a", ev(i, "Stop"));
    const at = store.read("a").map((r) => r.at);
    expect(at.at(-1)).toBe(19);
    expect(at.length).toBeLessThan(20);
    expect(readFileSync(join(dir, "a.jsonl"), "utf8").length).toBeLessThan(600);
  });
  test("a history fault never reaches the hook", () => {
    const broken = { append: () => { throw new Error("disk full"); }, read: () => [], workspaces: () => [] };
    expect(() => recordHistory("a", { hook_event_name: "Stop" }, broken)).not.toThrow();
  });
});

describe("summarize", () => {
  const turn: HistoryRecord[] = [
    ev(0, "SessionStart"),
    ev(0, "UserPromptSubmit"),
    ev(10 * S, "PreToolUse", { tool: "Bash", id: "a", cls: "test" }),
    ev(40 * S, "PostToolUse", { tool: "Bash", id: "a", cls: "test" }),
    ev(50 * S, "PreToolUse", { tool: "Edit", id: "b" }),
    ev(60 * S, "Notification"),
    ev(80 * S, "PostToolUse", { tool: "Edit", id: "b" }),
    ev(100 * S, "Stop"),
    ev(160 * S, "UserPromptSubmit"),
    ev(170 * S, "Stop"),
  ];

  test("splits a turn into model, tool, permission and user time", () => {
    const s = summarize(turn);
    expect(s.turns).toBe(2);
    expect(s.turnMs).toBe(110 * S);
    expect(s.toolMs).toBe((30 + 10) * S);
    expect(s.permissionMs).toBe(20 * S);
    expect(s.userMs).toBe(60 * S);
    expect(s.modelMs).toBe(110 * S - 40 * S - 20 * S);
    expect(s.tools.Bash).toEqual({ count: 1, ms: 30 * S });
    expect(s.bash.test).toEqual({ count: 1, ms: 30 * S });
  });
  test("a long gap is away, not waiting", () => {
    const s = summarize([ev(0, "UserPromptSubmit"), ev(S, "Stop"), ev(10 * 3600 * S, "UserPromptSubmit"), ev(10 * 3600 * S + S, "Stop")]);
    expect(s.userMs).toBe(0);
    expect(s.awayMs).toBe(10 * 3600 * S - S);
  });
  test("an idle notification after the turn waits on nobody; records may arrive unsorted", () => {
    const s = summarize([ev(100, "Notification"), ev(50, "Stop"), ev(0, "UserPromptSubmit")]);
    expect(s.permissionMs).toBe(0);
    expect(s.turnMs).toBe(50);
  });
  test("a tool with no post (blocked or killed) is dropped at the next stop", () => {
    const s = summarize([ev(0, "UserPromptSubmit"), ev(1, "PreToolUse", { tool: "Bash", id: "x" }), ev(9, "Stop")]);
    expect(s.toolMs).toBe(0);
    expect(s.modelMs).toBe(9);
  });
  test("parallel tool calls count their overlap once, so the split still adds up", () => {
    const s = summarize([
      ev(0, "UserPromptSubmit"),
      ev(0, "PreToolUse", { tool: "Read", id: "a" }),
      ev(0, "PreToolUse", { tool: "Grep", id: "b" }),
      ev(10 * S, "PostToolUse", { tool: "Read", id: "a" }),
      ev(10 * S, "PostToolUse", { tool: "Grep", id: "b" }),
      ev(20 * S, "Stop"),
    ]);

    expect(s.toolMs).toBe(10 * S);
    expect(s.modelMs).toBe(10 * S);
    expect(s.tools.Read).toEqual({ count: 1, ms: 10 * S });
  });
  test("a failed tool closes like a finished one", () => {
    const s = summarize([ev(0, "UserPromptSubmit"), ev(S, "PreToolUse", { tool: "Bash", id: "a" }), ev(5 * S, "PostToolUseFailure", { tool: "Bash", id: "a" }), ev(6 * S, "Stop")]);
    expect(s.toolMs).toBe(4 * S);
    expect(s.tools.Bash?.count).toBe(1);
  });
  test("counts check runs by class, with failures and queue time", () => {
    const s = summarize([
      { kind: "check", at: 1, repo: "r", command: "bun test", cls: "test", queuedMs: 100, runMs: 4000, exit: 0 },
      { kind: "check", at: 2, repo: "r", command: "bun test", cls: "test", queuedMs: 50, runMs: 2000, exit: 1 },
    ]);

    expect(s.checks.test).toEqual({ count: 2, ms: 6000, failed: 1, queuedMs: 150 });
  });
});

describe("recordCheck", () => {
  const queued = { pid: 1, ws: "w", repo: "r", command: "bun test --token=x", queuedAtMs: 1000 };
  test("a run records its queue time, run time, exit and class, with the full command and its secrets blanked", () => {
    const store = fileStore(dir);
    recordCheck(queued, 4000, 9000, 1, { store });
    expect(store.read("w")).toEqual([{ kind: "check", at: 9000, repo: "r", command: "bun test", full: "bun test --token=***", group: "test", cls: "test", queuedMs: 3000, runMs: 5000, exit: 1, waitsMs: { overhead: 3000 } }]);
  });
  test("a run that read Nx output keeps its cache counts on the record", () => {
    const store = fileStore(dir);
    recordCheck(queued, 4000, 9000, 0, { store, nx: { hit: 2, miss: 1, replay: 0, startupMs: 700 } });
    expect(store.read("w")[0]).toMatchObject({ exit: 0, nx: { hit: 2, miss: 1, replay: 0, startupMs: 700 } });
  });
  test("giving up records the wait and no run", () => {
    const store = fileStore(dir);
    recordCheck(queued, 7000, undefined, 75, { store });
    expect(store.read("w")[0]).toMatchObject({ queuedMs: 6000, runMs: 0, exit: 75 });
  });
  test("a heavy run keeps its flag and its wait split by cause", () => {
    const store = fileStore(dir);
    recordCheck({ ...queued, heavy: true }, 4000, 9000, 0, { store, waitsMs: { [WaitCause.Heavy]: 2000, [WaitCause.HeadOfLine]: 1000 } });
    expect(store.read("w")[0]).toMatchObject({ heavy: true, waitsMs: { heavy: 2000, headOfLine: 1000 } });
  });
  test("the wait no poll measured is queue bookkeeping, and a detached run's inherited wait is its own cause", () => {
    const store = fileStore(dir);
    recordCheck(queued, 4000, 9000, 0, { store, waitsMs: { [WaitCause.Load]: 2500 } });
    recordCheck({ ...queued, hold: { stamp: "t", passDir: "" } }, 4000, 9000, 0, { store, waitsMs: { [WaitCause.Queue]: 1000 } });
    expect(store.read("w").map((r) => r.kind === "check" && r.waitsMs)).toEqual([{ load: 2500, overhead: 500 }, { queue: 1000, detached: 2000 }]);
  });
  test("a run with no wait has no split or flag", () => {
    const store = fileStore(dir);
    recordKilled({ ...queued, queuedAtMs: 4000 }, 4000, 5000, 130, { store });
    expect(store.read("w")[0]).not.toContainKey("waitsMs");
    expect(store.read("w")[0]).not.toContainKey("heavy");
  });
  test("a run records its outcome for the progress bar; a run that never started, timed out or was stopped records none", () => {
    const saved = process.env.OVERBRIDGE_ROOT;
    process.env.OVERBRIDGE_ROOT = dir;

    try {
      checkOutcomes();
    } finally {
      saved === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved);
    }
  });

  const checkOutcomes = () => {
    const store = fileStore(dir);
    expect(readLocalFacts("w")).toEqual({});
    recordCheck(queued, 4000, 9000, 1, { store });
    expect(readLocalFacts("w").checks).toEqual({ "r\tbun test --token=***": { failAt: 9000 } });
    recordCheck(queued, 7000, undefined, 75, { store });
    recordKilled(queued, 7000, 8000, 130, { store });
    recordCheck(queued, 7000, 8000, CheckExit.TimedOut, { store });
    recordCheck(queued, 7000, 8000, CheckExit.Stalled, { store });
    expect(readLocalFacts("w").checks).toEqual({ "r\tbun test --token=***": { failAt: 9000 } });
    recordCheck(queued, 9000, 9500, 0, { store });
    expect(readLocalFacts("w").checks).toEqual({ "r\tbun test --token=***": { failAt: 9000, okAt: 9500 } });
  };

  test("a failing store never throws", () => {
    const broken = { append: () => { throw new Error("full"); }, read: () => [], workspaces: () => [] };
    expect(() => recordCheck(queued, 2000, 3000, 0, { store: broken })).not.toThrow();
  });
});

describe("report", () => {
  test("duration", () => {
    expect([duration(120), duration(3400), duration(45_000), duration(252_000), duration(3_900_000)]).toEqual(["120ms", "3.4s", "45s", "4m12s", "1h05m"]);
  });
  test("summaries respect the window and name; lines mention the split", () => {
    const store = fileStore(dir);
    store.append("a", ev(0, "UserPromptSubmit"));
    store.append("a", ev(1000, "Stop"));
    store.append("b", ev(1, "Stop"));
    expect(summaries(store, undefined, "a")).toHaveLength(1);
    expect(summaries(store, 500, undefined, 2000).find((r) => r.ws === "a")?.summary.turns).toBe(0);
    const text = summaryLines(summaries(store, undefined, "a")[0]!).join("\n");
    expect(text).toContain("a: 1 turn");
    expect(text).toContain("model");
  });
});
