import { describe, expect, test } from "bun:test";
import { Action, Keyset, legendOf, resolve } from "../src/keys";
import { type HistoryRecord, summarize } from "../src/history";
import { commandRows } from "../src/history-report";
import { COMMAND_COLUMNS, dashboardView, COMMAND_DEFAULT, COMMAND_PRESETS, DENIAL_DEFAULT, listCommands, listDenials, renderCommands, renderDenials } from "../src/perf-views";
import { type CommandRow, emptySummary, type WorkspaceSummary } from "../src/history-report";
import type { RepoSummary } from "../src/history";
import type { DenialRow } from "../src/denial";
import { PROC_DEFAULT, procRows, renderProcs } from "../src/perf-procs";
import { GroupKind, type UsageGroup } from "../src/proc-usage";
import { REVIEW_DEFAULTS, renderMobReview, reviewerList, runList } from "../src/perf-review";
import type { ReviewerTally } from "../src/history";
import type { WsReview } from "../src/review-metrics";
import { callColumns, type RecentCall } from "../src/recent-calls";
import { checkRows, isQueueOrder, queueColumns, RECENT_COLUMNS, renderChecks, type RecentCheck } from "../src/checks";
import { type Ticket, queueView } from "../src/check-queue";
import { cyclePreset, type SortState, sortRows, stepColumn } from "../src/table-sort";

import { ranked, REPO_COLUMNS, renderPerf, renderRepos, WORKSPACE_COLUMNS } from "../src/perf-run";

const strip = (s: string) => Bun.stripANSI(s);

describe("the keys", () => {
  test("< > [ ] move the sort column and S flips it, in every sortable pane", () => {
    for (const keyset of [Keyset.perfSessions, Keyset.perfCommands, Keyset.perfDenials, Keyset.perfHuman, Keyset.perfErrors, Keyset.perfHooks, Keyset.perfTimeouts, Keyset.perfUsage, Keyset.perfReviews, Keyset.perfFindings, Keyset.perfProcs, Keyset.checksQueue, Keyset.checksRecent]) {
      expect(resolve(keyset, ">")).toBe(Action.SortNext);
      expect(resolve(keyset, "]")).toBe(Action.SortNext);
      expect(resolve(keyset, "<")).toBe(Action.SortPrev);
      expect(resolve(keyset, "[")).toBe(Action.SortPrev);
      expect(resolve(keyset, "S")).toBe(Action.SortDir);
    }
  });

  test("tab and shift-tab move between the dashboard's tables, which sort with the same keys", () => {
    expect(resolve(Keyset.perfDashboard, "tab")).toBe(Action.NextTable);
    expect(resolve(Keyset.perfDashboard, "shift-tab")).toBe(Action.PrevTable);
    expect(resolve(Keyset.perfDashboard, ">")).toBe(Action.SortNext);
    expect(resolve(Keyset.perfDashboard, "S")).toBe(Action.SortDir);
    expect(resolve(Keyset.perfDashboard, "s")).toBeUndefined();
    expect(legendOf(Keyset.perfDashboard)).toContain("tab table");
  });

  test("s still cycles the presets where it did", () => {
    expect(resolve(Keyset.perfCommands, "s")).toBe(Action.Sort);
    expect(resolve(Keyset.perfSessions, "s")).toBeUndefined();
  });

  test("the legend names the column keys once", () => {
    expect(legendOf(Keyset.perfCommands)).toContain("</> column");
    expect(legendOf(Keyset.perfCommands)).toContain("S asc/desc");
  });
});

const cmd = (label: string, o: Partial<CommandRow>): CommandRow => ({ source: "bash", label, cls: "other", count: 1, ms: 1000, maxMs: 1000, failed: 0, queuedMs: 0, fulls: [], ctx: 0, ctxN: 0, ...o });

describe("commands", () => {
  const rows = [cmd("slow", { ms: 9000, count: 1, maxMs: 9000 }), cmd("many", { ms: 5000, count: 50, maxMs: 200 }), cmd("mid", { ms: 5000, count: 5, failed: 3 }), cmd("check", { source: "check", ms: 100, count: 2 })];
  const labels = (sort: SortState | undefined) => listCommands(rows, "all", sort).map((r) => r.label);

  test("the default is the slowest single run, equal rows by most total time", () => {
    expect(labels(COMMAND_DEFAULT)).toEqual(["slow", "mid", "check", "many"]);
  });

  test("every column sorts, both ways", () => {
    expect(labels({ column: "command", desc: false })).toEqual(["check", "many", "mid", "slow"]);
    expect(labels({ column: "from", desc: false })).toEqual(["slow", "many", "mid", "check"]);
    expect(labels({ column: "runs", desc: true })).toEqual(["many", "mid", "check", "slow"]);
    expect(labels({ column: "mean", desc: true })[0]).toBe("slow");
    expect(labels({ column: "worst", desc: false })[0]).toBe("many");
    expect(labels({ column: "fail", desc: true })[0]).toBe("mid");
  });

  test("a tie keeps the default order whichever way it sorts", () => {
    // many and mid both took 5000ms
    expect(labels({ column: "total", desc: false }).slice(1, 3)).toEqual(["many", "mid"]);
    expect(labels({ column: "total", desc: true }).slice(1, 3)).toEqual(["many", "mid"]);
  });

  test("s steps through the presets: total, runs, worst, mean", () => {
    expect(cyclePreset({ column: "total", desc: true }, COMMAND_COLUMNS, COMMAND_PRESETS)?.column).toBe("runs");
  });

  test("the header marks the sorted column and keeps its width", () => {
    const plain = renderCommands(listCommands(rows, "all"), { selected: 0, offset: 0 }, { height: 20, width: 110, windowLabel: "7d" }, "all").map(strip)[1]!;
    const marked = renderCommands(listCommands(rows, "all"), { selected: 0, offset: 0 }, { height: 20, width: 110, windowLabel: "7d", sort: { column: "runs", desc: true } }, "all").map(strip);
    expect(marked[1]).toContain("▼runs");
    expect(marked[0]).toContain("by runs ▼");
    expect(marked[1]!.length).toBe(plain.length);
  });
});

const denial = (rule: string, o: Partial<DenialRow>): DenialRow => ({ source: "guard", rule, reason: "r", count: 1, workspaces: ["w"], tools: ["Bash"], commandClasses: [], firstAt: 0, lastAt: 0, ...o });

describe("denials", () => {
  const rows = [denial("a", { count: 5, lastAt: 10 }), denial("b", { count: 9, lastAt: 5, workspaces: ["w", "x"] }), denial("c", { count: 5, lastAt: 20, source: "user" })];
  const rules = (sort: SortState | undefined) => listDenials(rows, sort).map((r) => r.rule);

  test("default order is most refused, then newest", () => {
    expect(rules(DENIAL_DEFAULT)).toEqual(["b", "c", "a"]);
  });

  test("each column sorts", () => {
    expect(rules({ column: "rule", desc: true })).toEqual(["c", "b", "a"]);
    expect(rules({ column: "from", desc: false })).toEqual(["b", "a", "c"]);
    expect(rules({ column: "ws", desc: true })[0]).toBe("b");
    expect(rules({ column: "last", desc: true })).toEqual(["c", "a", "b"]);
    expect(rules({ column: "count", desc: false })).toEqual(["c", "a", "b"]);
  });

  test("the header marks the column", () => {
    expect(renderDenials(listDenials(rows, { column: "last", desc: false }), { selected: 0, offset: 0 }, { height: 20, width: 120, windowLabel: "7d", sort: { column: "last", desc: false } }).map(strip)[1]).toContain("last seen▲");
  });
});

const grp = (name: string, o: Partial<UsageGroup>): UsageGroup => ({ kind: GroupKind.Workspace, name, cpuPercent: 1, rssKb: 1, procs: 1, roots: [], subagents: [], ...o });

describe("processes", () => {
  const snapshot = { at: 0, cpuSeconds: {}, groups: [grp("busy", { cpuPercent: 80, procs: 3 }), grp("big", { rssKb: 900, procs: 9 }), grp("stray", { kind: GroupKind.Stray, cpuPercent: 0, rssKb: 5 }), grp("zed", { cpuPercent: 80 })] };
  const names = (sort: SortState | undefined) => procRows(snapshot, { tree: false, expanded: new Set(), sort }).map((r) => r.group);

  test("strays stay on top whatever the column and direction", () => {
    expect(names(PROC_DEFAULT)).toEqual(["stray", "busy", "zed", "big"]);
    expect(names({ column: "cpu", desc: false })[0]).toBe("stray");
    expect(names({ column: "mem", desc: true })).toEqual(["stray", "big", "busy", "zed"]);
  });

  test("each column sorts the rest, equal rows by name", () => {
    expect(names({ column: "workspace", desc: true })).toEqual(["stray", "zed", "busy", "big"]);
    expect(names({ column: "procs", desc: true })).toEqual(["stray", "big", "busy", "zed"]);
    expect(names({ column: "cpu", desc: true }).slice(1, 3)).toEqual(["busy", "zed"]);
  });

  test("the header marks the column", () => {
    const text = renderProcs(procRows(snapshot, { tree: false, expanded: new Set(), sort: PROC_DEFAULT }), { selected: 0, offset: 0 }, { height: 20, width: 100, windowLabel: "", sort: PROC_DEFAULT }, { snapshot, tree: false, now: 1 }).map(strip);
    expect(text[1]).toContain("▼cpu");
    expect(text[0]).toContain("by cpu ▼");
  });
});

const tally = (name: string, o: Partial<ReviewerTally> = {}): ReviewerTally => ({ name, inScope: true, found: { changeRequested: 0, nit: 1, future: 0 }, kept: { changeRequested: 0, nit: 1, future: 0 }, status: "ok", ...o });
const panel = (at: number, repo: string, ws: string, reviewers: ReviewerTally[]): WsReview => ({ ws, record: { kind: "review", at, repo, tree: `t${at}`, own: true, reviewers, skipped: [], status: "ok" } });

describe("mob review", () => {
  const reviews = [panel(100, "app", "w1", [tally("a", { ms: 60_000 }), tally("b", { ms: 600_000 })]), panel(200, "lib", "w2", [tally("a", { ms: 60_000 })])];

  test("reviewers sort by any column; a reviewer with no value goes last either way", () => {
    expect(reviewerList(reviews, {}, { column: "reviewer", desc: true }).map((r) => r.name)).toEqual(["b", "a"]);
    expect(reviewerList(reviews, {}, { column: "runs", desc: true })[0]?.name).toBe("a");
    expect(reviewerList(reviews, {}, { column: "p95", desc: true }).map((r) => r.name)).toEqual(["b", "a"]);
    expect(reviewerList(reviews, {}, { column: "cost", desc: false })).toHaveLength(2);
    expect(reviewerList(reviews, {}, REVIEW_DEFAULTS.reviewers)).toHaveLength(2);
  });

  test("panels are newest first by default and sort by any column", () => {
    expect(runList(reviews, {}).map((r) => r.record.at)).toEqual([200, 100]);
    expect(runList(reviews, {}, { column: "ago", desc: true }).map((r) => r.record.at)).toEqual([100, 200]);
    expect(runList(reviews, {}, { column: "rev", desc: true })[0]?.record.at).toBe(100);
    expect(runList(reviews, {}, { column: "repo", desc: false })[0]?.record.repo).toBe("app");
  });

  test("the panels header names every counted column, so each sorted column shows its marker", () => {
    for (const column of ["rev", "found", "kept", "fixed", "wall"]) {
      const screen = renderMobReview({ list: { kind: "review runs", rows: runList(reviews, {}) }, selected: 0, offset: 0, height: 24, width: 140, windowLabel: "7d", state: { mode: "runs", sort: { column, desc: true } }, message: "", now: 1000 }).map(strip);

      expect(screen[1]).toMatch(new RegExp(`▼${column}|${column}▼`));
    }
  });
});

describe("workspaces and repos", () => {
  const ws = (name: string, turns: number, turnMs: number): WorkspaceSummary => ({ ws: name, summary: { ...emptySummary(), turns, turnMs }, stages: [], denials: [] });

  test("each column of the sessions table sorts, and the header marks it", () => {
    const list = [ws("a", 1, 500), ws("b", 9, 100), ws("c", 5, 900)];
    const by = (column: string, desc: boolean) => sortRows(ranked(list), WORKSPACE_COLUMNS, { column, desc }).map((w) => w.ws).join("");

    expect(by("turns", true)).toBe("bca");
    expect(by("in turns", true)).toBe("cab");
    expect(by("workspace", true)).toBe("cba");
    expect(renderPerf(list, 0, { offset: 0, height: 24, width: 120, windowLabel: "7d" }, "", { column: "model", desc: true }).map(strip)[1]).toContain("▼model");
    expect(renderPerf(list, 0, { offset: 0, height: 24, width: 120, windowLabel: "7d" }, "", { column: "model", desc: true }).map(strip)[0]).toContain("by model ▼");
  });

  test("each column of the repo table sorts, and the header marks it", () => {
    const repos: RepoSummary[] = [
      { repo: "x", count: 1, ms: 50, queuedMs: 9, failed: 0, groups: {} },
      { repo: "y", count: 7, ms: 10, queuedMs: 1, failed: 2, groups: {} },
    ];

    const by = (column: string, desc: boolean) => sortRows(repos, REPO_COLUMNS, { column, desc }).map((r) => r.repo).join("");

    expect(by("runs", true)).toBe("yx");
    expect(by("run time", true)).toBe("xy");
    expect(by("failed", true)).toBe("yx");
    expect(by("repo", false)).toBe("xy");
    expect(renderRepos(repos, 0, { offset: 0, height: 20, width: 120, windowLabel: "7d" }, "", { column: "queued", desc: true }).map(strip)[1]).toContain("▼queued");
  });
});

const call = (id: string, o: Partial<RecentCall>): RecentCall => ({ ws: "w", tool: "Bash", start: 0, failed: false, id, turn: 0, ...o });

describe("calls", () => {
  const calls = [call("a", { start: 300, end: 400, label: "git", cls: "git" }), call("b", { start: 200, end: 1200, label: "bun", failed: true, cls: "test" }), call("c", { start: 100, label: "sleep", tool: "REPL" })];
  const ids = (id: string, desc: boolean, all = true) => sortRows(calls, callColumns(all), { column: id, desc }).map((c) => c.id).join("");

  test("started lists the newest first on the first press", () => {
    expect(stepColumn(undefined, callColumns(true), 1)).toEqual({ column: "started", desc: false });
    expect(ids("started", false)).toBe("abc");
  });

  test("each column sorts; a call with no end has no took and goes last", () => {
    expect(ids("took", true)).toBe("bac");
    expect(ids("took", false)).toBe("abc");
    expect(ids("tool", false)).toBe("abc");
    expect(ids("what", false)).toBe("bac");
    expect(ids("class", false)).toBe("abc");
    expect(ids("result", true)).toBe(ids("result", false).split("").reverse().join(""));
  });

  test("the tool column exists only where every tool is listed", () => {
    expect(callColumns(true).some((c) => c.id === "tool")).toBe(true);
    expect(callColumns(false).some((c) => c.id === "tool")).toBe(false);
  });
});

const ticket = (pid: number, queuedAtMs: number, extra: Partial<Ticket> = {}): Ticket => ({ pid, ws: `w${pid}`, repo: "app", command: "just test", queuedAtMs, rank: 0, icon: "x", ...extra });

describe("the check views", () => {
  const rows = checkRows(queueView([ticket(1, 1000, { runPid: 11, runningSinceMs: 2000, repo: "z" }), ticket(2, 3000, { repo: "a" }), ticket(3, 4000, { repo: "m", command: "just lint" })]), {});
  const order = (column: string, desc: boolean) => sortRows(rows, queueColumns(), { column, desc }).map((r) => r.ticket.pid).join("");

  test("rows carry their place in the queue, and sorting by it restores that order", () => {
    expect(rows.map((r) => r.order)).toEqual([0, 1, 2]);
    expect(order("queue", false)).toBe("123");
    expect(order("queue", true)).toBe("321");
  });

  test("each column sorts", () => {
    expect(order("repo", false)).toBe("231");
    expect(order("workspace", true)).toBe("321");
    expect(order("command", false)).toBe("312");
    expect(order("state", true)[0]).toBe("1");
  });

  test("only queue order allows a move", () => {
    expect(isQueueOrder(undefined)).toBe(true);
    expect(isQueueOrder({ column: "queue", desc: false })).toBe(true);
    expect(isQueueOrder({ column: "queue", desc: true })).toBe(false);
    expect(isQueueOrder({ column: "repo", desc: false })).toBe(false);
  });

  test("the header marks the queue column and the sorted one", () => {
    const header = renderChecks(rows, { selected: 0, offset: 0, height: 9, width: 120, message: "", now: 10_000, sort: { column: "repo", desc: false } }).map(strip);
    expect(header[1]).toContain("repo▲");
    expect(header[0]).toContain("by repo ▲");
  });

  test("the recent runs sort by result, wait and run time", () => {
    const run = (at: number, repo: string, runMs: number, queuedMs: number, exit = 0): RecentCheck => ({ ws: "w", record: { kind: "check", at, repo, command: "t", cls: "other", runMs, queuedMs, exit } });
    const list = [run(300, "a", 50, 5), run(200, "b", 90, 1, 1), run(100, "c", 10, 9)];
    const repos = (column: string, desc: boolean) => sortRows(list, RECENT_COLUMNS, { column, desc }).map((r) => r.record.repo).join("");

    expect(repos("ended", false)).toBe("abc");
    expect(repos("run", true)).toBe("bac");
    expect(repos("wait", true)).toBe("cab");
    expect(repos("repo", true)).toBe("cba");
  });
});

describe("the dashboard's tables", () => {
  const call = (at: number, ms: number, id: string, tool: string): HistoryRecord[] => [
    { kind: "claude", at, event: "PreToolUse", tool, id },
    { kind: "claude", at: at + ms, event: "PostToolUse", tool, id },
  ];

  const s = summarize([{ kind: "claude", at: 0, event: "SessionStart" }, { kind: "claude", at: 1, event: "UserPromptSubmit" }, ...call(10, 5000, "a", "Bash"), ...call(6000, 100, "b", "Read"), ...call(6200, 100, "c", "Read"), ...call(6400, 100, "d", "Read"), { kind: "claude", at: 9000, event: "Stop" }]);
  const toolRows = (text: string[]) => text.flatMap((l) => (/^ {2}(Bash|Read) /.test(strip(l)) ? [strip(l).trim().split(" ")[0]] : []));

  test("it lists its sortable tables in order, each with the line its section starts on", () => {
    const view = dashboardView(s, 1, commandRows(s));
    const ids = view.tables.map((t) => t.id);

    expect(ids).toContain("tools");
    expect(strip(view.lines[view.tables.find((t) => t.id === "tools")!.line]!)).toContain("Time in each tool");
  });

  test("the default order is most time first", () => {
    expect(toolRows(dashboardView(s, 1, []).lines)).toEqual(["Bash", "Read"]);
  });

  test("a table sorts by the column the pane gives it, both ways, and says so in its title", () => {
    const calls = dashboardView(s, 1, [], { sorts: new Map([["tools", { column: "calls", desc: true }]]) });

    expect(toolRows(calls.lines)).toEqual(["Read", "Bash"]);
    expect(strip(calls.lines.find((l) => strip(l).startsWith("Time in each tool"))!)).toContain("by calls ▼");
    expect(strip(calls.lines.find((l) => strip(l).trimStart().startsWith("tool "))!)).toContain("▼calls");
    expect(toolRows(dashboardView(s, 1, [], { sorts: new Map([["tools", { column: "name", desc: false }]]) }).lines)).toEqual(["Bash", "Read"]);
    expect(toolRows(dashboardView(s, 1, [], { sorts: new Map([["tools", { column: "name", desc: true }]]) }).lines)).toEqual(["Read", "Bash"]);
  });

  test("the focused table's title is marked and the others are not", () => {
    const text = dashboardView(s, 1, commandRows(s), { focus: "tools" }).lines.map(strip);

    expect(text.filter((l) => l.startsWith("▸ "))).toEqual(["▸ Time in each tool · by time ▼"]);
  });

  test("sorting one table leaves the other tables as they were", () => {
    const idle = [{ ws: "a", idleDays: 9 }, { ws: "b", idleDays: 30 }];
    const base = dashboardView(s, 1, commandRows(s), { idle });
    const sorted = dashboardView(s, 1, commandRows(s), { idle, sorts: new Map([["tools", { column: "calls", desc: true }]]) });
    const tools = base.tables.find((table) => table.id === "tools")!;
    const after = base.tables.find((table) => table.id === "idle")!.line;

    expect(sorted.tables.map((table) => table.line)).toEqual(base.tables.map((table) => table.line));
    expect(sorted.lines.slice(0, tools.line)).toEqual(base.lines.slice(0, tools.line));
    expect(after).toBeGreaterThan(tools.line);
    expect(sorted.lines.slice(after)).toEqual(base.lines.slice(after));
  });

  test("the extra tables sort too, and a column sorts every row, not only the default top", () => {
    const idle = [{ ws: "a", idleDays: 9 }, { ws: "b", idleDays: 30 }];
    const denials = [denial("x", { count: 9 }), denial("y", { count: 1 })];
    const sorts = new Map<string, SortState>([["idle", { column: "idle", desc: true }], ["denials", { column: "rule", desc: true }]]);
    const view = dashboardView(s, 1, [], { idle, denials, sorts });
    const text = view.lines.map(strip);
    const at = (prefix: string) => text.findIndex((l) => l.startsWith(prefix));

    expect(at("  b ")).toBeGreaterThan(-1);
    expect(at("  b ")).toBeLessThan(at("  a "));
    expect(at("  guard      y")).toBeLessThan(at("  guard      x"));
    expect(view.tables.map((table) => table.id)).toEqual(expect.arrayContaining(["idle", "denials"]));

    const many = Array.from({ length: 9 }, (_, i) => denial(`r${i}`, { count: 9 - i }));
    const lowest = dashboardView(s, 1, [], { denials: many, sorts: new Map([["denials", { column: "count", desc: false }]]) }).lines.map(strip);

    expect(lowest.some((l) => l.includes("r8"))).toBe(true);
    expect(lowest.some((l) => l.includes("r0"))).toBe(false);
  });

  test("a table with no rows is not focusable", () => {
    expect(dashboardView(s, 1, [], { idle: [] }).tables.map((table) => table.id)).not.toContain("idle");
  });
});
