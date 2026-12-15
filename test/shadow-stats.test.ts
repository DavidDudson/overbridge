import { describe, expect, test } from "bun:test";
import { mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileStore } from "../src/history";
import { hookRecords, shadowOf } from "../src/hook-stats";
import { parseShadowLine } from "../src/shadow-stats-run";
import { GATE_CALLS, GATE_DAYS, type ShadowRecord, shadowLine, shadowSummary } from "../src/shadow-stats";

const DAY = 86_400_000;

/** `n` runs spread evenly from `from` over `days` days. */
const runs = (n: number, from: number, days: number) => Array.from({ length: n }, (_, i) => from + Math.round((i * days * DAY) / Math.max(1, n - 1)));
const bad = (at: number, rule = "outside-workspace"): ShadowRecord => ({ at, kind: "verdict", rule });
const failed = (at: number): ShadowRecord => ({ at, kind: "error" });

describe("shadowSummary", () => {
  test("nothing recorded is nothing to show", () => {
    expect(shadowSummary([], [])).toBeUndefined();
  });

  test.each([
    ["the gate holds at the exact thresholds", [], runs(5000, 1000, 7), true],
    ["one call short", [], runs(4999, 1000, 7), false],
    ["a day short", [], runs(6000, 1000, 6.9), false],
    ["a mismatch before the runs does not count against them", [bad(500)], runs(5000, 1000, 7), true],
    ["a mismatch inside the runs restarts the count", [bad(1000 + 3 * DAY)], runs(5000, 1000, 7), false],
    ["a failed run restarts it too", [failed(1000 + 3 * DAY)], runs(5000, 1000, 7), false],
  ])("%s", (_name, records, times, ready) => {
    expect(shadowSummary(records, times)?.ready).toBe(ready);
  });

  test("counts calls and days since the last mismatch, and groups mismatches by rule", () => {
    const records: ShadowRecord[] = [bad(100), bad(110, "bash-text-4"), bad(120), failed(130)];
    const s = shadowSummary(records, [90, 140, 140 + DAY, 140 + 2.5 * DAY]);

    expect(s).toEqual({ compared: 4, mismatches: 3, errors: 1, byRule: [{ rule: "outside-workspace", count: 2 }, { rule: "bash-text-4", count: 1 }], calls: 3, days: 2.5, ready: false });
    expect(GATE_CALLS).toBe(5000);
    expect(GATE_DAYS).toBe(7);
  });
});

describe("parseShadowLine", () => {
  test.each<[string, string, ShadowRecord | undefined]>([
    ["a mismatch", '{"at":7,"ws":"w","tool":"Read","kind":"reason","rule":"ci-wait","ts":{"verdict":"allow"}}', { at: 7, kind: "reason", rule: "ci-wait" }],
    ["a failed run has no rule", '{"at":8,"ws":"w","kind":"error","error":"payload: bad"}', { at: 8, kind: "error" }],
    ["an unknown kind", '{"at":9,"kind":"other"}', undefined],
    ["a torn line", '{"at":9,"ki', undefined],
    ["no time", '{"kind":"error"}', undefined],
  ])("%s", (_name, line, want) => {
    expect(parseShadowLine(line)).toEqual(want);
  });
});

describe("the Rust shadow run's timing record", () => {
  test("is a history record the hook timing store reads, and counts as one compared call", () => {
    const dir = mkdtempSync(join(tmpdir(), "shadow-timing-"));

    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "ws1.jsonl"), '{"kind":"hook","at":100,"hook":"guard","event":"PreToolUse","tool":"Read","ms":1.3,"boot":0,"stages":{"compare":1.3},"outcome":"ok","impl":"rust"}\n');

    const records = hookRecords("ws1", fileStore(dir).read("ws1"));

    expect(shadowOf(records, [])).toMatchObject({ compared: 1, mismatches: 0, calls: 1, ready: false });
  });
});

describe("shadowLine", () => {
  test("clean and not yet ready", () => {
    expect(shadowLine({ compared: 1204, mismatches: 0, errors: 0, byRule: [], calls: 1204, days: 2.1, ready: false })).toBe("shadow guard: 1,204 compared · 0 mismatches · gate 1,204/5,000 calls, 2.1/7 days: not ready");
  });

  test("mismatches name their rules, and a failed run is counted apart", () => {
    const line = shadowLine({ compared: 9000, mismatches: 1, errors: 2, byRule: [{ rule: "ci-wait", count: 1 }], calls: 40, days: 0.3, ready: false });

    expect(line).toBe("shadow guard: 9,000 compared · 1 mismatch, 2 failed runs (ci-wait 1) · gate 40/5,000 calls, 0.3/7 days: not ready");
  });

  test("ready", () => {
    expect(shadowLine({ compared: 6000, mismatches: 0, errors: 0, byRule: [], calls: 6000, days: 8, ready: true })).toContain("8/7 days: ready");
  });
});
