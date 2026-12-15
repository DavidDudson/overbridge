import { describe, expect, test } from "bun:test";
import type { ClaudeRecord, HookRecord } from "../src/history";
import { dominantStage, hookLines, hookRows, missingPre, worstOffenders, type WsHookRecord } from "../src/hook-stats";

const hook = (over: Partial<HookRecord>): WsHookRecord => ({ ws: "w", record: { kind: "hook", at: 1, hook: "guard", event: "PreToolUse", ms: 100, boot: 40, stages: { rules: 30 }, outcome: "ok", ...over } });

describe("dominantStage", () => {
  test("names the biggest part", () => {
    expect(dominantStage({ ms: 100, boot: 40, stages: { rules: 30 } })).toEqual({ stage: "boot", ms: 40 });
    expect(dominantStage({ ms: 200, boot: 10, stages: { server: 150, state: 5 } })).toEqual({ stage: "server", ms: 150 });
  });

  test("time no stage covers is other", () => {
    expect(dominantStage({ ms: 500, boot: 10, stages: { rules: 20 } })).toEqual({ stage: "other", ms: 470 });
  });
});

describe("hookRows", () => {
  test("p50, p95 and max per hook and event, slowest p95 first", () => {
    const slow = [10, 20, 30, 40, 1000].map((ms) => hook({ ms }));
    const fast = [1, 2].map((ms) => hook({ hook: "hook", ms }));
    const rows = hookRows([...fast, ...slow]);

    expect(rows.map((r) => r.hook)).toEqual(["guard", "hook"]);
    expect(rows[0]).toMatchObject({ runs: 5, p50: 30, p95: 1000, max: 1000 });
  });

  test("splits one hook and event by implementation, a record with no impl being ts", () => {
    const rows = hookRows([hook({ ms: 50 }), hook({ ms: 60, impl: "ts" }), hook({ ms: 5, impl: "rust" })]);

    expect(rows.map((r) => [r.impl, r.runs, r.max])).toEqual([
      ["ts", 2, 60],
      ["rust", 1, 5],
    ]);
  });

  test("counts blocks and errors", () => {
    const [row] = hookRows([hook({ outcome: "block" }), hook({ outcome: "error" }), hook({ outcome: "ok" })]);

    expect(row).toMatchObject({ blocked: 1, errors: 1 });
  });
});

describe("worstOffenders", () => {
  test("the slowest runs first, with the stage that dominated", () => {
    const out = worstOffenders([hook({ ms: 50 }), hook({ ms: 900, boot: 5, stages: { server: 800 }, tool: "Bash" }), hook({ ms: 70 })], 2);

    expect(out.map((o) => o.ms)).toEqual([900, 70]);
    expect(out[0]).toMatchObject({ stage: "server", stageMs: 800, tool: "Bash", impl: "ts" });
  });
});

const call = (event: ClaudeRecord["event"], id: string, at = 10): ClaudeRecord => ({ kind: "claude", at, event, tool: "Bash", id });

describe("missingPre", () => {
  test("a finished call with no PreToolUse record is one a hook never recorded", () => {
    expect(missingPre([call("PreToolUse", "a"), call("PostToolUse", "a"), call("PostToolUse", "b"), call("PostToolUseFailure", "c")])).toEqual({ calls: 3, missing: 2 });
  });

  test("a call that ended before the window is not counted", () => {
    expect(missingPre([call("PostToolUse", "old", 1)], 5)).toEqual({ calls: 0, missing: 0 });
  });
});

describe("hookLines", () => {
  test("says so when nothing is recorded", () => {
    expect(hookLines([], [], { calls: 0, missing: 0 })[0]).toContain("no hook runs");
  });

  test("shows rows, the slowest runs and the missing starts", () => {
    const all = [hook({ ms: 1500, boot: 1400, stages: {} })];
    const text = hookLines(hookRows(all), worstOffenders(all), { calls: 10, missing: 2 }).join("\n");

    expect(text).toContain("1.5s");
    expect(text).toContain("boot");
    expect(text).toContain("2 of 10");
    expect(text).toContain("ts");
    expect(hookLines(hookRows([hook({ impl: "rust" })]), [], { calls: 1, missing: 0 }).join("\n")).toContain("rust");
    expect(hookLines(hookRows([hook({ impl: "rust" })]), [], { calls: 1, missing: 0 }, { compared: 3, mismatches: 0, errors: 0, byRule: [], calls: 3, days: 0, ready: false }).at(-1)).toBe("shadow guard: 3 compared · 0 mismatches · gate 3/5,000 calls, 0/7 days: not ready");
  });
});
