import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { FIXTURE, record } from "../tools/record-sweep-fixtures";

/** The golden file the Rust removal rules (crates/ob-sweep) replay. `bun tools/record-sweep-fixtures.ts` rewrites it. */
test("proto/fixtures/sweep/cases.json is what the TypeScript removal rules record", () => {
  expect(JSON.parse(readFileSync(FIXTURE, "utf8"))).toEqual(JSON.parse(JSON.stringify(record())));
});

test("the recorded cases reach every verdict, reaper outcome and review plan action", () => {
  const r = record();

  expect(new Set(r.verdict.map((c) => c.verdict))).toEqual(new Set(["keep", "merged-unsaved", "remove"]));
  expect(r.reap.some((c) => c.steps.some((s) => s.unsaved.length > 0))).toBe(true);
  expect(r.reap.some((c) => c.steps.some((s) => Object.keys(s.faults).length > 0))).toBe(true);
  expect(r.reap.some((c) => c.steps.some((s) => s.removed.length > 0))).toBe(true);
  expect(r.plan.some((c) => c.plan.open.length > 0)).toBe(true);
  expect(r.plan.some((c) => c.plan.refresh.length > 0)).toBe(true);
  expect(r.plan.some((c) => c.plan.finish.length > 0)).toBe(true);
  expect(r.tick.some((c) => c.report.failed.length > 0)).toBe(true);
});
