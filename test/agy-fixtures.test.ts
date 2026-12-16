import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { FIXTURE, record } from "../tools/record-agy-fixtures";

/** The golden file the Rust agy translation (crates/ob-hook/src/agy.rs) replays. `bun tools/record-agy-fixtures.ts` rewrites it. */
test("proto/fixtures/agy/cases.json is what the TypeScript agy translation records", () => {
  expect(JSON.parse(readFileSync(FIXTURE, "utf8"))).toEqual(JSON.parse(JSON.stringify(record())));
});

test("the recorded cases reach every tool class of the translation", () => {
  const names = new Set(record().translate.map((c) => c.out.tool_name));

  expect(names).toEqual(new Set([undefined, "Bash", "Read", "LS", "Grep", "Glob", "Write", "Edit", "MultiEdit", "AgyUnreadable", "search_web", "ask_question", "manage_subagents"]));
});
