import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { FIXTURE, record } from "../tools/record-watch-fixtures";

/** The golden file the Rust watch rules (crates/ob-watch) replay. `bun tools/record-watch-fixtures.ts` rewrites it. */
test("proto/fixtures/watch/cases.json is what the TypeScript watch rules record", async () => {
  expect(JSON.parse(readFileSync(FIXTURE, "utf8"))).toEqual(JSON.parse(JSON.stringify(await record())));
});

test("the recorded cases reach every trigger kind, nudge decision and block verdict", async () => {
  const r = await record();

  expect(new Set(r.triggers.flatMap((c) => c.triggers.map((t) => t.kind)))).toEqual(new Set(["feedback", "conflict", "ci"]));
  expect(new Set(r.decide.map((c) => c.decision.act))).toEqual(new Set(["send", "hold", "flag"]));
  expect(new Set(r.verdict.map((c) => c.decision.verdict))).toEqual(new Set(["wait", "merged", "changed", "gone"]));
});
