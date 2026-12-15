import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { FIXTURE, record } from "../tools/record-webhook-fixtures";

/** The golden file the Rust receiver (crates/obd) replays. `bun tools/record-webhook-fixtures.ts` rewrites it. */
test("proto/fixtures/webhook/cases.json is what src/webhook.ts records", async () => {
  expect(JSON.parse(readFileSync(FIXTURE, "utf8"))).toEqual(JSON.parse(JSON.stringify(await record())));
});

test("the recorded deliveries cover each status the receiver answers", async () => {
  const statuses = new Set((await record()).delivery.flatMap((d) => d.replies.map((r) => r.status)));

  expect([...statuses].sort()).toEqual([200, 202, 400, 401, 404, 405, 413, 500, 503]);
});
