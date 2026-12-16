import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { FIXTURE, record } from "../tools/record-orchestrator-fixtures";

/** The golden file the Rust orchestrator guard (crates/ob-guard) replays. `bun tools/record-orchestrator-fixtures.ts` rewrites it. */
test("proto/fixtures/orchestrator/cases.json is what the TypeScript orchestrator guard records", () => {
  expect(JSON.parse(readFileSync(FIXTURE, "utf8"))).toEqual(JSON.parse(JSON.stringify(record())));
});

test("the recorded cases reach every kind of answer", () => {
  const r = record();

  expect(new Set(r.map((c) => c.expect.verdict))).toEqual(new Set(["allow", "block", "nudge"]));
  expect(r.filter((c) => c.expect.verdict === "block" && c.expect.reason?.includes("guard_propose")).length).toBeGreaterThan(3);
});
