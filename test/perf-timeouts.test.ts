import { describe, expect, test } from "bun:test";
import { type CheckRecord, classifyCommand } from "../src/history";
import { listTimeouts, renderTimeouts, suggestedRule, timeoutRows } from "../src/perf-timeouts";

const run = (over: Partial<CheckRecord>): CheckRecord => ({ kind: "check", at: 1_000, repo: "web", command: "nx run", full: "nx run portal:build", cls: classifyCommand("nx run portal:build"), queuedMs: 0, runMs: 50_000, exit: 0, ...over });

const strip = (s: string) => Bun.stripANSI(s);

describe("timeoutRows", () => {
  const rows = timeoutRows([
    run({}),
    run({ exit: 124, runMs: 120_000, limitS: 120, at: 5_000 }),
    run({ exit: 124, runMs: 120_000, limitS: 120, at: 6_000 }),
    run({ exit: 137, runMs: 61_000 }),
    run({ exit: 75, runMs: 0 }),
    run({ exit: 143, killed: true }),
    run({ exit: 1 }),
    run({ full: "eslint .", command: "eslint" }),
  ]);

  test("counts every way the queue pushed back, per command", () => {
    expect(rows[0]).toMatchObject({ command: "nx run portal:build", runs: 7, passed: 1, failed: 1, timedOut: 2, stalled: 1, gaveUp: 1, killed: 1, stopped: 4, hitPct: 57, limitS: 120, slowestPassMs: 50_000, lastStopAt: 6_000 });
  });

  test("a command never stopped has no last stop and sorts after one that was", () => {
    expect(rows[1]).toMatchObject({ command: "eslint .", stopped: 0, hitPct: 0 });
    expect(rows[1]!.lastStopAt).toBeUndefined();
  });

  test("a killed run and a plain failure are not pushed back", () => {
    const only = timeoutRows([run({ exit: 143, killed: true }), run({ exit: 2 })]);

    expect(only[0]).toMatchObject({ stopped: 0, killed: 1, failed: 1 });
  });
});

describe("listTimeouts and renderTimeouts", () => {
  const rows = timeoutRows([run({ exit: 124, limitS: 120, runMs: 120_000 }), run({ full: "eslint .", command: "eslint", exit: 124 })]);

  test("sorts by column", () => {
    expect(listTimeouts(rows, { column: "command", desc: false }).map((r) => r.command)).toEqual(["eslint .", "nx run portal:build"]);
  });

  test("draws a row per command and a rule for the selected one", () => {
    const lines = renderTimeouts(listTimeouts(rows, { column: "command", desc: true }), { selected: 0, offset: 0 }, { height: 20, width: 140, windowLabel: "24h" }).map(strip);

    expect(lines.some((l) => l.includes("nx run portal:build") && l.includes("120s"))).toBe(true);
    expect(lines.some((l) => l.includes("timeout-rules") && l.includes("seconds: 180"))).toBe(true);
  });

  test("says so when there are no runs", () => {
    expect(renderTimeouts([], { selected: 0, offset: 0 }, { height: 20, width: 100, windowLabel: "24h" }).map(strip).some((l) => l.includes("no check runs"))).toBe(true);
  });
});

describe("suggestedRule", () => {
  test("rounds 1.5x the slowest run up to 30 s", () => {
    expect(suggestedRule("tsc -b", 200)).toContain("seconds: 300");
    expect(suggestedRule("tsc -b", 121)).toContain("seconds: 210");
  });
});
