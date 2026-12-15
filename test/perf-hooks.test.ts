import { describe, expect, test } from "bun:test";
import type { HistoryRecord, HistoryStore, HookRecord } from "../src/history";
import type { HookRow } from "../src/hook-stats";
import { HOOK_DEFAULT, HOOKS_CHROME, hookView, listHooks, renderHooks } from "../src/perf-hooks";

const row = (over: Partial<HookRow>): HookRow => ({ hook: "guard", event: "PreToolUse", impl: "ts", runs: 10, p50: 20, p95: 80, max: 200, bootP95: 60, blocked: 0, errors: 0, worstStage: "boot", ...over });

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

describe("listHooks", () => {
  const rows = [row({ hook: "hook", p95: 10, runs: 99 }), row({ hook: "guard", p95: 900, runs: 5 })];

  test("starts with the slowest p95", () => {
    expect(listHooks(rows, HOOK_DEFAULT).map((r) => r.hook)).toEqual(["guard", "hook"]);
  });

  test("sorts by any column, either way", () => {
    expect(listHooks(rows, { column: "runs", desc: true }).map((r) => r.runs)).toEqual([99, 5]);
    expect(listHooks(rows, { column: "runs", desc: false }).map((r) => r.runs)).toEqual([5, 99]);
  });
});

const store = (by: Record<string, HistoryRecord[]>): HistoryStore => ({ append: () => undefined, read: (ws, since = 0) => (by[ws] ?? []).filter((r) => r.at >= since), workspaces: () => Object.keys(by) });

describe("hookView", () => {
  test("reads the window from the timing files and the missing starts from the history", () => {
    const run = (at: number, ms: number): HookRecord => ({ kind: "hook", at, hook: "guard", event: "PreToolUse", ms, boot: 10, stages: {}, outcome: "ok" });
    const view = hookView(100, store({ w: [run(50, 999), run(150, 40)] }), store({ w: [{ kind: "claude", at: 160, event: "PostToolUse", tool: "Bash", id: "x" }] }));

    expect(view.rows).toMatchObject([{ runs: 1, max: 40 }]);
    expect(view.missing).toEqual({ calls: 1, missing: 1 });
    expect(view.shadow).toBeUndefined();
  });

  test("the shadow gate reads its own evidence, not the window, and the rows show each impl", () => {
    const run = (at: number, ms: number, impl: "ts" | "rust"): HookRecord => ({ kind: "hook", at, hook: "guard", event: "PreToolUse", ms, boot: 0, stages: {}, outcome: "ok", impl });
    const view = hookView(100, store({ w: [run(50, 9, "rust"), run(150, 4, "rust"), run(160, 40, "ts")] }), store({}), () => ({ records: [{ at: 120, kind: "verdict", rule: "outside-workspace" }], runs: [50, 150, 200] }));

    expect(view.rows.map((r) => [r.impl, r.runs])).toEqual([["ts", 1], ["rust", 1]]);
    expect(view.shadow).toMatchObject({ compared: 3, mismatches: 1, calls: 2, ready: false });
  });
});

describe("renderHooks", () => {
  test("draws one row per hook event inside the box, and says why when empty", () => {
    const view = { rows: [row({ impl: "rust" })], offenders: [], missing: { calls: 4, missing: 1 } };
    const lines = renderHooks(view, view.rows, 0, 0, 20, 100, "24h", HOOK_DEFAULT, HOOKS_CHROME).map(strip);

    expect(lines.some((l) => l.includes("impl") && l.includes("event"))).toBe(true);
    expect(lines.some((l) => l.includes("PreToolUse") && l.includes("rust"))).toBe(true);
    expect(lines.some((l) => l.includes("PreToolUse") && l.includes("80ms"))).toBe(true);
    expect(lines.some((l) => l.includes("1 of 4 tool calls"))).toBe(true);
    expect(lines.some((l) => l.includes("shadow guard"))).toBe(false);
    expect(renderHooks({ ...view, shadow: { compared: 1204, mismatches: 0, errors: 0, byRule: [], calls: 1204, days: 2, ready: false } }, view.rows, 0, 0, 20, 100, "24h", HOOK_DEFAULT, HOOKS_CHROME).map(strip).some((l) => l.includes("shadow guard: 1,204 compared · 0 mismatches · gate 1,204/5,000 calls, 2/7 days: not ready"))).toBe(true);
    expect(renderHooks({ rows: [], offenders: [], missing: { calls: 0, missing: 0 } }, [], 0, 0, 12, 100, "1h", undefined, HOOKS_CHROME).map(strip).some((l) => l.includes("no hook runs yet"))).toBe(true);
  });
});
