import { describe, expect, test } from "bun:test";
import { ChecksMode, RECENT_COLUMNS } from "../src/checks";
import { callColumns } from "../src/recent-calls";
import { summarize } from "../src/history";
import { emptySummary, type CommandRow, type WorkspaceSummary } from "../src/history-report";
import { ERROR_DEFAULT } from "../src/perf-errors";
import { HOOK_DEFAULT } from "../src/perf-hooks";
import { PROC_DEFAULT } from "../src/perf-procs";
import { RUN_COLUMNS, REVIEW_DEFAULTS, REVIEWER_COLUMNS } from "../src/perf-review";
import { TIMEOUT_DEFAULT } from "../src/perf-timeouts";
import { USAGE_DEFAULT } from "../src/perf-usage";
import { COMMAND_DEFAULT, dashboardView, DENIAL_DEFAULT, renderCommands, listCommands } from "../src/perf-views";
import { REPO_COLUMNS, renderPerf, WORKSPACE_COLUMNS } from "../src/perf-run";
import { DASH_DEFAULTS, RECENT_CALLS_DEFAULT, RECENT_CHECKS_DEFAULT, REPO_DEFAULT, WORKSPACE_DEFAULT } from "../src/stats-defaults";
import { sortRows, sortTitle, type Column, type SortState } from "../src/table-sort";

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");
const busy = summarize([{ kind: "claude", at: 0, event: "SessionStart" }, { kind: "claude", at: 1, event: "UserPromptSubmit" }, { kind: "claude", at: 9000, event: "Stop" }]);

// SAFETY: only ids are read, and no row is passed to a column of another row type.
const erase = <T>(columns: readonly Column<T>[]) => columns as readonly Column<never>[];
const has = (columns: readonly Column<never>[], s: SortState) => columns.some((c) => c.id === s.column);

describe("stats default sorts", () => {
  test("every default names a real column and runs descending", () => {
    const pairs: [readonly Column<never>[], SortState][] = [
      [erase(WORKSPACE_COLUMNS), WORKSPACE_DEFAULT],
      [erase(REPO_COLUMNS), REPO_DEFAULT],
      [erase(REVIEWER_COLUMNS), REVIEW_DEFAULTS.reviewers],
      [erase(RUN_COLUMNS), REVIEW_DEFAULTS.runs],
      [erase(RECENT_COLUMNS), RECENT_CHECKS_DEFAULT],
      [erase(callColumns(true)), RECENT_CALLS_DEFAULT],
      [erase(callColumns(false)), RECENT_CALLS_DEFAULT],
    ];

    for (const [columns, sort] of pairs) {
      expect(has(columns, sort)).toBe(true);
      expect(sort.desc).toBe(true);
    }

    for (const s of [COMMAND_DEFAULT, DENIAL_DEFAULT, ERROR_DEFAULT, HOOK_DEFAULT, PROC_DEFAULT, TIMEOUT_DEFAULT, USAGE_DEFAULT, ...DASH_DEFAULTS.values()]) expect(s.desc).toBe(true);
  });

  test("the chosen metrics", () => {
    expect(COMMAND_DEFAULT.column).toBe("worst");
    expect(HOOK_DEFAULT.column).toBe("p95");
    expect(REVIEW_DEFAULTS).toEqual({ reviewers: { column: "p95", desc: true }, runs: { column: "wall", desc: true } });
    expect(RECENT_CHECKS_DEFAULT.column).toBe("run");
    expect(RECENT_CALLS_DEFAULT.column).toBe("took");
    expect(ChecksMode.Queue).toBe("queue");
  });

  test("every dashboard table has a default that its columns know", () => {
    // SAFETY: the fixture fills only the fields the dashboard tables read; the rest of a Summary is unused here.
    const view = dashboardView(
      { ...emptySummary(), toolMs: { Bash: { count: 1, ms: 5 }, Read: { count: 9, ms: 1 } } } as never,
      1,
      [],
      { idle: [{ ws: "a", idleDays: 9 }, { ws: "b", idleDays: 30 }] },
    );

    for (const table of view.tables) {
      const sort = DASH_DEFAULTS.get(table.id);

      expect(sort).toBeDefined();
      expect(table.columns.some((c) => c.id === sort!.column)).toBe(true);
    }
  });

  test("a dashboard table opens sorted by its default, marked in its title, and a pane sort replaces it", () => {
    const idle = [{ ws: "a", idleDays: 9 }, { ws: "b", idleDays: 30 }];
    const text = dashboardView(busy, 1, [], { idle }).lines.map(strip);

    expect((text.find((l) => l.includes("Idle claims")) ?? "")).toContain("by idle ▼");
    expect(text.findIndex((l) => l.startsWith("  b "))).toBeLessThan(text.findIndex((l) => l.startsWith("  a ")));

    const flipped = dashboardView(busy, 1, [], { idle, sorts: new Map([["idle", { column: "workspace", desc: false }]]) }).lines.map(strip);

    expect(flipped.findIndex((l) => l.startsWith("  a "))).toBeLessThan(flipped.findIndex((l) => l.startsWith("  b ")));
  });

  test("commands list the slowest run first, and the header says so", () => {
    const row = (label: string, maxMs: number): CommandRow => ({ source: "bash", label, cls: "other", count: 1, ms: 10, maxMs, failed: 0, queuedMs: 0, fulls: [], ctx: 0, ctxN: 0 });
    const rows = listCommands([row("quick", 5), row("slow", 900), row("mid", 50)], "all");

    expect(rows.map((r) => r.label)).toEqual(["slow", "mid", "quick"]);

    const screen = renderCommands(rows, { selected: 0, offset: 0 }, { height: 20, width: 110, windowLabel: "7d", sort: COMMAND_DEFAULT }, "all").map(strip);

    expect(screen[0]).toContain("by worst ▼");
    expect(screen[1]).toContain("▼worst");
  });

  test("session rows start with the workspace that spent most time working", () => {
    const ws = (name: string, turnMs: number): WorkspaceSummary => ({ ws: name, summary: { ...emptySummary(), turnMs } });
    const sorted = sortRows([ws("a", 10), ws("b", 500), ws("c", 50)], WORKSPACE_COLUMNS, WORKSPACE_DEFAULT);

    expect(sorted.map((w) => w.ws)).toEqual(["b", "c", "a"]);
    expect(sortTitle(WORKSPACE_DEFAULT, WORKSPACE_COLUMNS)).toBe("by in turns ▼");
    expect(renderPerf(sorted, 0, { offset: 0, height: 20, width: 120, windowLabel: "7d" }, "", WORKSPACE_DEFAULT).map(strip)[0]).toContain("by in turns ▼");
  });
});
