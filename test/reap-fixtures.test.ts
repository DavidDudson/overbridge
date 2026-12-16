import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { FIXTURE, record } from "../tools/record-reap-fixtures";

/** The golden file the Rust reap pass (crates/obd) replays. `bun tools/record-reap-fixtures.ts` rewrites it. */
test("proto/fixtures/reap/cases.json is what src/reap.ts records", async () => {
  expect(JSON.parse(readFileSync(FIXTURE, "utf8"))).toEqual(JSON.parse(JSON.stringify(await record())));
});

test("the recorded passes kill, move, retry and spare", async () => {
  const { reap } = await record();
  const [first, dry, unreadable, failed] = reap;

  expect(first?.killed.flat().length).toBeGreaterThan(0);
  expect(first?.removed.length).toBeGreaterThan(0);
  expect(dry?.killed.flat()).toEqual([]);
  expect(unreadable?.report?.orphans).toEqual([]);
  expect(failed?.report?.failed.length).toBeGreaterThan(0);
});
