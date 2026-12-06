import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DENIAL_SORTS, denialRows, failureDenial, failureSource, guardDenial, mergeDenialRows, normalizeReason, recordDenial, ruleId, sortDenials } from "../src/denial";
import type { JsonObject } from "../src/json";
import { type DenialRecord, fileStore, type HistoryRecord, summarize } from "../src/history";
import { computeViews, denialTableLines, summaries, summaryLines } from "../src/history-report";
import { historyReport } from "../src/history-cli";
import { buildExport, denialExportLines } from "../src/stats-export";
import { dashboardLines, renderDenials } from "../src/perf-views";
import { loadPerf, type PerfViews, readPerfCache, refreshPerf, writePerfCache } from "../src/perf-cache";

const S = 1000;
const strip = (s: string) => s.replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, "");
const stop: HistoryRecord = { kind: "claude", at: 1, event: "Stop" };
const denial = (at: number, over: Partial<DenialRecord> = {}): DenialRecord => ({ kind: "denial", at: at * S, source: "guard", tool: "Bash", rule: "guard:branch-changes-go-through-overbridge-checkout", reason: "branch changes go through `overbridge checkout`", ...over });

let dir: string;

const fill = (store: ReturnType<typeof fileStore>, records: readonly HistoryRecord[]) => {
  for (const r of records) store.append("w1", r);
};

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "overbridge-denial-"));
});

afterEach(() => rmSync(dir, { recursive: true, force: true }));

describe("normalizeReason and ruleId", () => {
  test("collapses paths, hashes and numbers, so one rule with other arguments is one case", () => {
    expect(normalizeReason("overbridge guard: /w/ws2/app/x.ts is outside workspace ws1")).toBe("<path> is outside workspace ws1");
    expect(normalizeReason("read ~/.ssh/id_rsa and ../x blocked")).toBe("read <path> and <path> blocked");
    expect(normalizeReason("commit 1a2b3c4d5e6f failed 3 times")).toBe("commit <hash> failed <n> times");
  });

  test("a quoted command to run instead is never kept", () => {
    expect(normalizeReason("bun is a compile run: run exactly: `overbridge check app -- bun build --token=hunter2`. Package runners")).toBe("bun is a compile run: run exactly: `<command>`. Package runners");
  });

  test("keeps slashes inside words and the quoted command shapes", () => {
    expect(normalizeReason("only `gh stack init/add/up` and and/or are allowed")).toBe("only `gh stack init/add/up` and and/or are allowed");
  });

  test("is cut to a bounded length", () => {
    expect(normalizeReason("x ".repeat(500)).length).toBeLessThanOrEqual(160);
  });

  test("a guard rule id is the source and the first words of its reason; other sources use the tool", () => {
    expect(ruleId("guard", "Bash", "Branch changes go through `overbridge checkout <repo>`, not git switch")).toBe("guard:branch-changes-go-through-overbridge-checkout");
    expect(ruleId("user", "Edit", "anything")).toBe("user:edit");
    expect(ruleId("guard", "Bash", "")).toBe("guard:unknown");
  });
});

describe("recording", () => {
  test("a guard denial keeps the rule, the reason and the Bash class, never the command", () => {
    const r = guardDenial({ tool_name: "Bash", tool_input: { command: "git switch secret-branch" } }, "branch changes go through `overbridge checkout`", 5);
    expect(r).toEqual({ kind: "denial", at: 5, source: "guard", tool: "Bash", rule: "guard:branch-changes-go-through-overbridge-checkout", reason: "branch changes go through `overbridge checkout`", cls: "git" });
    expect(JSON.stringify(r)).not.toContain("secret-branch");
  });

  test("a file tool has no class", () => {
    expect(guardDenial({ tool_name: "Write", tool_input: { file_path: "/x/y" } }, "outside workspace", 1).cls).toBeUndefined();
  });

  test("failureSource tells a user rejection, the classifier and a permission rule apart, and ignores the rest", () => {
    expect(failureSource("The user doesn't want to proceed with this tool use. The tool use was rejected")).toBe("user");
    expect(failureSource("Permission for this action has been denied by the auto mode classifier. Reason: x")).toBe("classifier");
    expect(failureSource("Permission to use Bash has been denied.")).toBe("permission");
    expect(failureSource("Exit code 1: tests failed")).toBeUndefined();
    expect(failureSource("Exit code 126: ./run.sh: Permission denied")).toBeUndefined();
    expect(failureSource("cat: /root/x: Permission denied\nExit code 1")).toBeUndefined();
    expect(failureSource("EACCES: permission denied, open '/x'")).toBeUndefined();
    expect(failureSource("Exit code 1\nThe user doesn't want ... (echoed by a script)")).toBeUndefined();
    expect(failureSource(undefined)).toBeUndefined();
    expect(failureSource("The user doesn't want to proceed", true)).toBeUndefined();
    expect(failureSource("hook blocking error: overbridge guard: outside workspace; permission denied")).toBeUndefined();
  });

  test("a failure that is a refusal becomes a record with fixed wording, not Claude's text", () => {
    const r = failureDenial({ tool_name: "Bash", tool_input: { command: "rm -rf build" }, error: "Permission for this action has been denied by the classifier. Reason: rm -rf build is destructive" }, 9);
    expect(r).toEqual({ kind: "denial", at: 9, source: "classifier", tool: "Bash", rule: "classifier:bash", reason: "the permission classifier blocked the tool call", cls: "other" });
    expect(JSON.stringify(r)).not.toContain("destructive");
    expect(failureDenial({ tool_name: "Bash", error: "Exit code 2" })).toBeUndefined();
  });

  test("recordDenial appends to the workspace's history, reads back, and skips a workspace-less call", () => {
    const store = fileStore(dir);
    recordDenial("w1", denial(1), store);
    recordDenial("", denial(2), store);
    expect(store.workspaces()).toEqual(["w1"]);
    expect(store.read("w1")).toEqual([denial(1)]);
  });

  test("a store that throws does not fail the caller", () => {
    expect(() => recordDenial("w1", denial(1), { append: () => { throw new Error("disk full"); }, read: () => [], workspaces: () => [] })).not.toThrow();
  });
});

describe("denialRows", () => {
  const ws = [
    { ws: "a", records: [denial(10), denial(20), denial(30, { source: "user", rule: "user:edit", tool: "Edit", reason: "r" }), stop] },
    { ws: "b", records: [denial(40, { reason: "newer wording" }), denial(5, { rule: "guard:other", reason: "o", cls: "other" })] },
  ];

  test("counts per source and rule across workspaces, most refused first", () => {
    const rows = denialRows(ws);
    expect(rows.map((r) => [r.rule, r.count, r.workspaces])).toEqual([
      ["guard:branch-changes-go-through-overbridge-checkout", 3, ["a", "b"]],
      ["user:edit", 1, ["a"]],
      ["guard:other", 1, ["b"]],
    ]);
    expect(rows[0]).toMatchObject({ source: "guard", reason: "newer wording", firstAt: 10 * S, lastAt: 40 * S, tools: ["Bash"], commandClasses: [] });
    expect(rows[2]!.commandClasses).toEqual(["other"]);
  });

  test("the same rule from another source is another case", () => {
    const rows = denialRows([{ ws: "a", records: [denial(1), denial(2, { source: "classifier" })] }]);
    expect(rows).toHaveLength(2);
  });

  test("a window drops older denials", () => {
    expect(denialRows(ws, 25 * S).map((r) => r.count)).toEqual([1, 1]);
    expect(denialRows(ws, 100 * S)).toEqual([]);
  });

  test("merging per-workspace folds equals folding them together", () => {
    const parts = ws.map((w) => denialRows([w]));
    expect(mergeDenialRows(parts)).toEqual(denialRows(ws));
  });

  test("sorts by count, last seen or workspaces hit", () => {
    const rows = denialRows(ws);
    expect(DENIAL_SORTS).toEqual(["count", "last", "workspaces"]);
    expect(sortDenials(rows, "last").map((r) => r.rule)[0]).toBe("guard:branch-changes-go-through-overbridge-checkout");
    expect(sortDenials(rows, "last").map((r) => r.rule)[1]).toBe("user:edit");
    expect(sortDenials(rows, "workspaces").map((r) => r.workspaces.length)).toEqual([2, 1, 1]);
  });

  test("a denial record does not disturb the summary", () => {
    expect(summarize([denial(1)]).turns).toBe(0);
  });
});

describe("views", () => {
  const records: HistoryRecord[] = [denial(100), denial(200), denial(300, { source: "user", rule: "user:bash", tool: "Bash", reason: "the user rejected the tool call" })];

  test("each window has the cases that fall inside it", () => {
    const store = fileStore(dir);
    fill(store, records);
    const now = 400 * S;
    const views = computeViews(store, now);
    expect(views["24h"]!.denials.map((r) => r.count)).toEqual([2, 1]);
    expect(Object.values(views).every((v) => Array.isArray(v.denials))).toBe(true);
  });

  test("history summaries carry the denial table lines", () => {
    const store = fileStore(dir);
    fill(store, records);
    const [row] = summaries(store, undefined, undefined, 500 * S);
    expect(row!.denials!.map((d) => d.count)).toEqual([2, 1]);
    const lines = summaryLines(row!).filter((l) => l.startsWith("  denied"));
    expect(lines).toHaveLength(2);
    expect(lines[0]).toContain("guard");
    expect(lines[0]).toContain("2×");
  });

  test("denialTableLines: source, rule, count, workspaces, last seen", () => {
    const [line] = denialTableLines(denialRows([{ ws: "w1", records }]), 400 * S);
    expect(line).toContain("guard      guard:branch-changes-go-through-overbridge-checkout");
    expect(line).toContain("2×");
    expect(line).toContain("1 ws");
    expect(line).toContain("last 3m");
  });

  test("renderDenials draws a row per case, the selected one's detail and a sort legend", () => {
    const rows = denialRows([{ ws: "w1", records }]);
    const screen = renderDenials(rows, 0, 0, 20, 140, "7d", "count", "", 400 * S).map(strip).join("\n");
    expect(screen).toContain("Tool denials · 7d · by count");
    expect(screen).toContain("guard:branch-changes-go-through-overbridge-checkout");
    expect(screen).toContain("why     branch changes go through");
    expect(screen).toContain("in      w1");
    expect(screen).toContain("2 cases, 3 denials");
    expect(screen).toContain("s order");
  });

  test("renderDenials says what is empty, and the dashboard lists the top cases", () => {
    expect(renderDenials([], 0, 0, 20, 100, "24h", "count").map(strip).join("\n")).toContain("no denials");
    const lines = dashboardLines(summarize([]), 1, [], { denials: denialRows([{ ws: "w1", records }]) }).map(strip);
    expect(lines.some((l) => l.includes("Tool denials"))).toBe(true);
  });

  test("a perf cache from before denials is recomputed", () => {
    const store = fileStore(dir);
    store.append("w1", denial(1));
    const file = join(dir, "perf.json");
    const views = refreshPerf(store, 10 * S, file, {});
    expect(readPerfCache(file)!.windows["all"]!.denials).toHaveLength(1);
    // SAFETY: the stale file is built by dropping the new field from every window, which is exactly what an older build wrote
    const stale = { ...views, windows: Object.fromEntries(Object.entries(views.windows).map(([label, { denials: _gone, ...rest }]) => [label, rest])) } as PerfViews;
    writePerfCache(stale, file);
    expect(readPerfCache(file)).toBeUndefined();
    expect(loadPerf({ read: () => readPerfCache(file), compute: () => views, now: 11 * S })).toBe(views);
  });

  test("history --by denials lists the cases, as JSON too", () => {
    const store = fileStore(dir);
    fill(store, records);
    const text = historyReport({ by: "denials", idle: false, json: false }, store, {}, 400 * S);
    expect(text.split("\n")).toHaveLength(2);
    expect(JSON.parse(historyReport({ by: "denials", idle: false, json: true }, store, {}, 400 * S))[0]).toMatchObject({ count: 2, source: "guard" });
    expect(historyReport({ by: "denials", idle: false, json: false }, fileStore(join(dir, "none")), {}, 1)).toBe("no denied tool calls yet");
  });
});

describe("export", () => {
  test("a denial line per case, with ISO first and last seen and the workspaces hit", () => {
    const lines = denialExportLines([
      { ws: "a", records: [denial(100), denial(200)] },
      { ws: "b", records: [denial(300)] },
    ]);

    expect(lines).toEqual([
      {
        denial: {
          source: "guard",
          rule: "guard:branch-changes-go-through-overbridge-checkout",
          reason: "branch changes go through `overbridge checkout`",
          count: 3,
          workspaces: 2,
          workspace_names: ["a", "b"],
          tools: ["Bash"],
          command_classes: [],
          first_seen: "1970-01-01T00:01:40.000Z",
          last_seen: "1970-01-01T00:05:00.000Z",
        },
      },
    ]);
  });

  test("buildExport adds the denial lines after the workspaces' own, under the manifest's exported_at, and cuts them to the window", () => {
    const lines = buildExport({ workspaces: [{ ws: "a", records: [denial(100), denial(200)] }], now: 1000 * S, since: 150 * S });
    expect(lines[0]).toMatchObject({ type: "manifest", exported_at: "1970-01-01T00:16:40.000Z" });
    expect(lines.filter((l) => "denial" in l)).toHaveLength(1);
    expect(lines).toContainEqual(expect.objectContaining({ denial: expect.objectContaining({ count: 1 }) }));
  });
});

describe("hooks write denials", () => {
  const savedRoot = process.env.OVERBRIDGE_ROOT;
  const CLI = join(import.meta.dir, "..", "src", "cli.ts");

  const run = (sub: string[], payload: JsonObject, env: Record<string, string>) =>
    Bun.spawnSync({ cmd: [process.execPath, CLI, ...sub], env: { ...process.env, OVERBRIDGE_ROOT: dir, OVERBRIDGE_SELF: "true", ...env }, stdin: Buffer.from(JSON.stringify(payload)), stdout: "pipe", stderr: "pipe" });

  const history = (ws: string) => fileStore(join(dir, ".overbridge", "history")).read(ws);

  afterEach(() => {
    savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  });

  test("the guard records the denial it makes in the workspace's history", () => {
    mkdirSync(join(dir, "w1", "app"), { recursive: true });
    const p = run(["guard"], { cwd: join(dir, "w1", "app"), tool_name: "Bash", tool_input: { command: "git switch other" } }, { OVERBRIDGE_NAME: "w1" });
    expect(p.exitCode).toBe(2);
    const [r] = history("w1");
    expect(r).toMatchObject({ kind: "denial", source: "guard", tool: "Bash", cls: "git", rule: expect.stringMatching(/^guard:branch-changes/) });
    expect(JSON.stringify(r)).not.toContain("other");
  });

  test("an orchestration tab's denial is filed under the tab, and a call in a workspace folder with no env under that workspace", () => {
    mkdirSync(join(dir, "w3", "app"), { recursive: true });
    run(["guard"], { cwd: dir, tool_name: "Bash", tool_input: { command: "git switch x" } }, { OVERBRIDGE_NAME: "", OVERBRIDGE_TAB: "@root" });
    expect(history("@root").filter((r) => r.kind === "denial")).toHaveLength(1);
    run(["guard"], { cwd: join(dir, "w3", "app"), tool_name: "Bash", tool_input: { command: "git switch x" } }, { OVERBRIDGE_NAME: "", OVERBRIDGE_TAB: "" });
    expect(history("w3").filter((r) => r.kind === "denial")).toHaveLength(1);
  });

  test("an allowed call records nothing", () => {
    mkdirSync(join(dir, "w1", "app"), { recursive: true });
    const p = run(["guard"], { cwd: join(dir, "w1", "app"), tool_name: "Bash", tool_input: { command: "git status" } }, { OVERBRIDGE_NAME: "w1" });
    expect(p.exitCode).toBe(0);
    expect(history("w1").filter((r) => r.kind === "denial")).toEqual([]);
  });

  test("the PostToolUseFailure hook records a user rejection and ignores an ordinary failure", () => {
    run(["hook"], { hook_event_name: "PostToolUseFailure", tool_name: "Edit", error: "The user doesn't want to proceed with this tool use." }, { OVERBRIDGE_NAME: "w2" });
    run(["hook"], { hook_event_name: "PostToolUseFailure", tool_name: "Bash", tool_input: { command: "false" }, error: "Exit code 1" }, { OVERBRIDGE_NAME: "w2" });
    const denials = history("w2").filter((r) => r.kind === "denial");
    expect(denials).toHaveLength(1);
    expect(denials[0]).toMatchObject({ source: "user", tool: "Edit", rule: "user:edit" });
  });
});
