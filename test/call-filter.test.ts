import { describe, expect, test } from "bun:test";
import { type CallFilter, CALL_KINDS, criteriaOf, filterCalls, filterChecks, filterCommands, filterNote, FilterKind, initialFilter, nextKind, nextThreshold, parseDuration, parseSize } from "../src/call-filter";
import type { RecentCall } from "../src/recent-calls";
import type { RecentCheck } from "../src/checks";
import type { CommandRow } from "../src/history-report";

const call = (id: string, start: number, ms: number | undefined, extra: Partial<RecentCall> = {}): RecentCall => {
  const base: RecentCall = { ws: "w", tool: "Bash", start, failed: false, id, turn: 1, label: "git status" };

  if (ms !== undefined) base.end = start + ms;

  return { ...base, ...extra };
};

describe("filter state", () => {
  test("/ cycles the kinds and wraps; t cycles the active threshold only", () => {
    let f = initialFilter();
    const seen = [f.kind];

    for (let i = 0; i < CALL_KINDS.length; i++) {
      f = nextKind(f, CALL_KINDS);
      seen.push(f.kind);
    }

    expect(seen).toEqual(["all", "slow", "failed", "retried", "large", "all"]);
    expect(nextThreshold(initialFilter())).toEqual(initialFilter());
    let slow: CallFilter = { ...initialFilter(), kind: FilterKind.Slow };
    expect(slow.slowMs).toBe(60_000);
    slow = nextThreshold(slow);
    expect(slow.slowMs).toBe(300_000);
    slow = nextThreshold(slow);
    expect(slow.slowMs).toBe(10_000);
    expect(nextThreshold({ ...initialFilter(), kind: FilterKind.Large }).largeChars).toBe(200_000);
  });

  test("the header words", () => {
    expect(filterNote(initialFilter())).toBe("");
    expect(filterNote({ ...initialFilter(), kind: FilterKind.Slow })).toBe("slow > 1m00s");
    expect(filterNote({ ...initialFilter(), kind: FilterKind.Large })).toBe("output > 50k chars");
    expect(filterNote({ ...initialFilter(), kind: FilterKind.Retried })).toBe("retried");
  });

  test("parses durations and sizes", () => {
    expect(parseDuration("30s")).toBe(30_000);
    expect(parseDuration("1m")).toBe(60_000);
    expect(parseDuration("1.5h")).toBe(5_400_000);
    expect(parseDuration("90")).toBe(90_000);
    expect(parseDuration("500ms")).toBe(500);
    expect(parseDuration("soon")).toBeUndefined();
    expect(parseDuration("0")).toBeUndefined();
    expect(parseSize("50k")).toBe(50_000);
    expect(parseSize("1200")).toBe(1200);
    expect(parseSize("big")).toBeUndefined();
  });
});

describe("filterCalls", () => {
  const calls = [call("a", 0, 5_000), call("b", 10_000, 90_000), call("c", 200_000, 1_000, { failed: true }), call("d", 300_000, undefined), call("e", 400_000, 100, { out: 80_000 })];
  const ids = (cs: RecentCall[]) => cs.map((c) => c.id);

  test("slow keeps calls over the threshold, never an open one", () => {
    expect(ids(filterCalls(calls, { slowerThanMs: 60_000 }))).toEqual(["b"]);
    expect(ids(filterCalls(calls, { slowerThanMs: 4_000 }))).toEqual(["a", "b"]);
  });

  test("failed, large and no filter", () => {
    expect(ids(filterCalls(calls, { failed: true }))).toEqual(["c"]);
    expect(ids(filterCalls(calls, { largerThanChars: 50_000 }))).toEqual(["e"]);
    expect(ids(filterCalls(calls, {}))).toEqual(["a", "b", "c", "d", "e"]);
  });

  test("slow is strictly over the threshold and large strictly over the size", () => {
    expect(ids(filterCalls([call("x", 0, 60_000), call("y", 0, 60_001)], { slowerThanMs: 60_000 }))).toEqual(["y"]);
    expect(ids(filterCalls([call("x", 0, 1, { out: 50_000 }), call("y", 0, 1, { out: 50_001 })], { largerThanChars: 50_000 }))).toEqual(["y"]);
  });

  test("large counts stderr too, and a call with no recorded size is never large", () => {
    expect(ids(filterCalls([call("x", 0, 1, { out: 30_000, err: 30_000 }), call("y", 0, 1)], { largerThanChars: 50_000 }))).toEqual(["x"]);
  });

  test("retried: the next call of the turn has the same shape", () => {
    const rows = [
      call("1", 0, 1_000, { pattern: "bun test" }),
      call("2", 2_000, 1_000, { pattern: "bun test" }),
      call("3", 4_000, 1_000, { pattern: "git diff" }),
      call("4", 6_000, 1_000, { pattern: "git diff", turn: 2 }),
      call("5", 8_000, 1_000, { pattern: "git diff", ws: "other" }),
      call("6", 10_000, 1_000, { tool: "REPL", label: undefined }),
      call("7", 12_000, 1_000, { tool: "REPL", label: undefined }),
    ];

    expect(ids(filterCalls(rows, { retried: true }))).toEqual(["1"]);
  });

  test("a different tool with the same label is not a retry; criteria combine", () => {
    expect(ids(filterCalls([call("1", 0, 1_000), call("2", 2_000, 1_000, { tool: "REPL" })], { retried: true }))).toEqual([]);
    expect(ids(filterCalls(calls, { slowerThanMs: 1_000, failed: true }))).toEqual([]);
    expect(criteriaOf({ ...initialFilter(), kind: FilterKind.Failed })).toEqual({ failed: true });
  });
});

const check = (at: number, runMs: number, exit = 0, command = "vitest run"): RecentCheck => ({ ws: "w", record: { kind: "check", at, repo: "r", command, cls: "test", queuedMs: 0, runMs, exit } });

describe("filterChecks", () => {
  test("slow, failed and retried", () => {
    const rows = [check(100_000, 5_000, 1), check(400_000, 120_000), check(500_000, 1_000, 0, "tsc")];

    expect(filterChecks(rows, { slowerThanMs: 60_000 })).toEqual([rows[1]!]);
    expect(filterChecks(rows, { failed: true })).toEqual([rows[0]!]);
    expect(filterChecks(rows, { retried: true })).toEqual([rows[0]!]);
    expect(filterChecks(rows, { largerThanChars: 1 })).toEqual([]);
  });
});

describe("filterCommands", () => {
  const row = (label: string, maxMs: number, failed: number): CommandRow => ({ label, source: "bash", cls: "other", count: 3, ms: maxMs * 2, maxMs, failed, queuedMs: 0, fulls: [], ctx: 0, ctxN: 0 });

  test("slow is the worst run, failed any failure; retried and large keep nothing", () => {
    const rows = [row("a", 90_000, 0), row("b", 1_000, 2)];

    expect(filterCommands(rows, { slowerThanMs: 60_000 }).map((r) => r.label)).toEqual(["a"]);
    expect(filterCommands(rows, { failed: true }).map((r) => r.label)).toEqual(["b"]);
    expect(filterCommands(rows, { retried: true })).toEqual([]);
    expect(filterCommands(rows, {})).toHaveLength(2);
  });
});
