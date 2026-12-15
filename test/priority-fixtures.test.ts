import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { FIXTURE, record } from "../tools/record-priority-fixtures";

/** The golden file the Rust priority pass (crates/obd) replays. `bun tools/record-priority-fixtures.ts` rewrites it. */
test("proto/fixtures/priority/cases.json is what src/cpu-priority.ts records", async () => {
  expect(JSON.parse(readFileSync(FIXTURE, "utf8"))).toEqual(JSON.parse(JSON.stringify(await record())));
});

test("the recorded passes renice, background, foreground and release", async () => {
  const { apply } = await record();
  const words = new Set(apply.flatMap((a) => a.commands.map((c) => c.slice(0, 2).join(" "))));

  expect(words.has("taskpolicy -b")).toBe(true);
  expect(words.has("taskpolicy -B")).toBe(true);
  expect([...words].some((w) => w.startsWith("renice"))).toBe(true);
  expect(apply.some((a) => a.result?.workspaces && Object.values(a.result.workspaces).some((w) => w.stuck > 0))).toBe(true);
});
