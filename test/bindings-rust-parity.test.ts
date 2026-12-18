import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { BINDING_PANES } from "../src/binding-types";
import { keyOwner } from "../src/bindings";

const RUST = readFileSync(join(import.meta.dir, "..", "crates", "ob-config", "src", "bindings.rs"), "utf8");
const TABLES = { sidebar: "SIDEBAR_KEYS", tickets: "TICKET_KEYS", prs: "PR_KEYS" } as const;

/** The rows of a Rust key table, a later row replacing an earlier one for the same key. */
function table(name: string): Map<string, string> {
  const body = RUST.match(new RegExp(`const ${name}: &\\[\\(&str, &str\\)\\] = &\\[([\\s\\S]*?)\\n\\];`))?.[1] ?? "";

  return new Map([...body.matchAll(/\("(.)", "([^"]+)"\)/g)].map((row) => [row[1]!, row[2]!]));
}

describe("the Rust binding key tables", () => {
  for (const pane of BINDING_PANES) {
    test(`${pane} names the owner TypeScript names for every printable key`, () => {
      const rows = table(TABLES[pane]);

      expect(rows.size).toBeGreaterThan(10);

      for (let code = 32; code < 127; code++) {
        const key = String.fromCharCode(code);

        if (/[0-9]/.test(key)) continue;

        expect({ key, owner: rows.get(key) }).toEqual({ key, owner: keyOwner(pane, key) });
      }
    });
  }
});
