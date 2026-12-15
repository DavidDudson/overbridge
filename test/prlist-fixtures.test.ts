import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { FIXTURE, READ_FIXTURE, record, recordReads } from "../tools/record-prlist-fixtures";

const stored = (path: string) => JSON.parse(readFileSync(path, "utf8"));

const plain = (value: unknown) => JSON.parse(JSON.stringify(value));

/** The golden files the Rust PR list code (crates/ob-gh) replays. `bun tools/record-prlist-fixtures.ts` rewrites them. */
test("crates/ob-gh/tests/fixtures/prlist.json is what the probes record", () => {
  expect(stored(FIXTURE)).toEqual(plain(record()));
});

test("crates/ob-gh/tests/fixtures/prlist-read.json is what the full read records", async () => {
  expect(stored(READ_FIXTURE)).toEqual(plain(await recordReads()));
});

test("the recorded reads cover merges, retries, failures, gates and both lists", async () => {
  const read = await recordReads();
  const names = read.prs.map((c) => c.name).join("|");

  expect(names).toContain("recent merges");
  expect(names).toContain("tried once more");
  expect(read.prs.some((c) => "error" in c.expected)).toBe(true);
  expect(read.reviews.some((c) => "error" in c.expected)).toBe(true);
  expect(read.reviews.some((c) => c.orgs.length === 2)).toBe(true);
  expect(read.gates.expected.some((r: { gated?: boolean }) => r.gated === true)).toBe(true);
});
