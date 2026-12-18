import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { keyOwner } from "../src/bindings";
import { allBindings, PRESS_KEYS } from "../src/keys";

/**
 * `overbridge keys` runs in Rust (`crates/ob-life/src/keys.rs`), which holds its own copy of the shared key table and of what
 * each pane already uses. The fixture is what these modules gave when it was written and the Rust tests pin their copy to it,
 * so a key added here without the fixture (and the Rust tables) fails this test; regenerate it from the modules, then update
 * `keys.rs` until `cargo test -p ob-life` passes.
 */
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

test("each pane's own keys are the ones the Rust command marks as taken", () => {
  for (const pane of ["sidebar", "tickets", "prs"] as const) {
    const owned: Record<string, string> = {};

    for (let code = 33; code < 127; code++) {
      const key = String.fromCharCode(code);
      const owner = keyOwner(pane, key);

      if (owner !== undefined) owned[key] = owner;
    }

    expect(owned).toEqual(FIXTURE.owners[pane] ?? {});
  }
});
