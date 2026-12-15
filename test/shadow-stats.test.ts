import { afterEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { GATE_CALLS, GATE_DAYS, type ShadowRecord, shadowLine, shadowSummary } from "../src/shadow-stats";
import { parseShadowLine, readShadowEvidence } from "../src/shadow-stats-run";

const DAY = 86_400_000;

/** `n` runs, spread evenly over the `days` whole days that start at day `from`. */
const runs = (n: number, from: number, days: number) => Array.from({ length: n }, (_, i) => (from + (i % days)) * DAY + 1000 + i);
const bad = (at: number, rule = "outside-workspace"): ShadowRecord => ({ at, kind: "verdict", rule });
const failed = (at: number): ShadowRecord => ({ at, kind: "error" });

describe("shadowSummary", () => {
  test("nothing recorded is nothing to show", () => {
    expect(shadowSummary([], [])).toBeUndefined();
  });

  test.each([
    ["the gate holds at the exact thresholds", [], runs(5000, 100, 7), true],
    ["one call short", [], runs(4999, 100, 7), false],
    ["a day short", [], runs(6000, 100, 6), false],
    ["a burst on two far days is not seven days of traffic", [], [...runs(4000, 100, 1), ...runs(2000, 107, 1)], false],
    ["a mismatch before the runs does not count against them", [bad(50 * DAY)], runs(5000, 100, 7), true],
    ["a mismatch inside the runs restarts the count", [bad(103 * DAY)], runs(5000, 100, 7), false],
    ["a failed run restarts it too", [failed(103 * DAY)], runs(5000, 100, 7), false],
  ])("%s", (_name, records, times, ready) => {
    expect(shadowSummary(records, times)?.ready).toBe(ready);
  });

  test("counts calls and days since the last mismatch, and groups mismatches by rule", () => {
    const records: ShadowRecord[] = [bad(100), bad(110, "bash-text-4"), bad(120), failed(130)];
    const s = shadowSummary(records, [90, 140, 140 + DAY, 140 + 2 * DAY, 141 + 2 * DAY]);

    expect(s).toEqual({ compared: 5, mismatches: 3, errors: 1, byRule: [{ rule: "outside-workspace", count: 2 }, { rule: "bash-text-4", count: 1 }], calls: 4, days: 3, ready: false });
    expect(GATE_CALLS).toBe(5000);
    expect(GATE_DAYS).toBe(7);
  });

  test("a long run list does not overflow the call stack", () => {
    expect(shadowSummary([], runs(300_000, 100, 7))).toMatchObject({ compared: 300_000, ready: true });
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

describe("readShadowEvidence", () => {
  const dirs: string[] = [];

  afterEach(() => {
    for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
  });

  const folder = () => {
    const d = mkdtempSync(join(tmpdir(), "shadow-evidence-"));

    dirs.push(d);

    return d;
  };

  test("reads the mismatches and the run times of every workspace, skipping torn and foreign lines", () => {
    const d = folder();

    writeFileSync(join(d, "a.jsonl"), '{"at":5,"kind":"verdict","rule":"ci-wait"}\n{"at":6,"ki\n');
    writeFileSync(join(d, "b.jsonl"), '{"at":7,"kind":"error"}\n');
    writeFileSync(join(d, "a.runs"), "100\n200\nnot-a-time\n");
    writeFileSync(join(d, "b.runs"), "300\n");
    writeFileSync(join(d, "notes.txt"), "999\n");

    expect(readShadowEvidence(d, 1)).toEqual({ records: [{ at: 5, kind: "verdict", rule: "ci-wait" }, { at: 7, kind: "error" }], runs: [100, 200, 300] });
  });

  test("a missing folder is empty", () => {
    expect(readShadowEvidence(join(folder(), "none"), 1)).toEqual({ records: [], runs: [] });
  });

  test("a file that cannot be read is a failed run now, so the gate starts over", () => {
    const d = folder();

    writeFileSync(join(d, "a.runs"), "100\n");
    // a directory named like a log cannot be read as a file
    mkdirSync(join(d, "b.jsonl"));

    expect(readShadowEvidence(d, 777).records).toEqual([{ at: 777, kind: "error", rule: "unreadable-file" }]);
  });
});

describe("shadowLine", () => {
  test("clean and not yet ready", () => {
    expect(shadowLine({ compared: 1204, mismatches: 0, errors: 0, byRule: [], calls: 1204, days: 2, ready: false })).toBe("shadow guard: 1,204 compared · 0 mismatches · gate 1,204/5,000 calls, 2/7 days: not ready");
  });

  test("mismatches name their rules, and a failed run is counted apart", () => {
    const line = shadowLine({ compared: 9000, mismatches: 1, errors: 2, byRule: [{ rule: "ci-wait", count: 1 }], calls: 40, days: 1, ready: false });

    expect(line).toBe("shadow guard: 9,000 compared · 1 mismatch, 2 failed runs (ci-wait 1) · gate 40/5,000 calls, 1/7 days: not ready");
  });

  test("ready", () => {
    expect(shadowLine({ compared: 6000, mismatches: 0, errors: 0, byRule: [], calls: 6000, days: 8, ready: true })).toContain("8/7 days: ready");
  });
});
