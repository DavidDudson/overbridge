import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { FIXTURE, record } from "../tools/record-reclaim-fixtures";

/** The golden file the Rust reclaimer (crates/obd) replays. `bun tools/record-reclaim-fixtures.ts` rewrites it. */
test("proto/fixtures/reclaim/cases.json is what src/reclaim.ts and src/pressure.ts record", async () => {
  expect(JSON.parse(readFileSync(FIXTURE, "utf8"))).toEqual(JSON.parse(JSON.stringify(await record())));
});

test("the recorded ladder reaches every rung and every way back", async () => {
  // SAFETY: every recorded pressure plan has an `actions` list of typed actions
  const actions = new Set((await record()).pressure.flatMap((c) => (c.plan as { actions: { type: string }[] }).actions.map((a) => a.type)));

  expect([...actions].sort()).toEqual(["deprioritise", "kill", "pause", "remove", "resume", "sleep", "unpause"]);
});
