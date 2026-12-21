import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { allBindings, PRESS_KEYS } from "../src/keys";

// Pinned to the Rust copy in crates/ob-life/src/keys.rs through key-owners.json: regenerate the fixture when a key changes.

interface Fixture {
  table: Array<[string, string[]]>;
  press: string[];
  owners: Record<string, Record<string, string>>;
}

const FIXTURE: Fixture = JSON.parse(readFileSync(new URL("../crates/ob-life/tests/fixtures/key-owners.json", import.meta.url), "utf8"));

test("the shared key table and the top panel press keys are the ones the Rust command prints", () => {
  expect(allBindings().map(([action, keys]) => [String(action), [...keys]])).toEqual(FIXTURE.table);
  expect([...PRESS_KEYS]).toEqual(FIXTURE.press);
});
