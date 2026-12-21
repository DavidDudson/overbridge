/**
 * Synthetic inputs (no real prompt, command or repo text) the GUI tests serve through the server's readers, and the frozen
 * view-model fixtures in `proto/fixtures/gui`: hand-edited source of truth. `test/gui-model.test.ts` and `test/gui-views.test.ts` hold
 * the TypeScript builders (`stats`, `review`) to them, and `crates/ob-proto/tests/gui.rs` and `crates/ob-view/tests/golden.rs` hold the Rust ones.
 */
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { JsonValue } from "../../src/json";
import type { State } from "../../src/state";

export const GUI_FIXTURES_DIR = join(import.meta.dir, "..", "..", "proto", "fixtures", "gui");

const AT = 1_760_000_000_000;

const state: State = {
  version: 1,
  workspaces: {
    ws1: { created: "2026-01-01T00:00:00.000Z", repos: { app: { branch: "feat/1-x", pr: 7 }, lib: {} } },
    ws2: { created: "2026-01-02T00:00:00.000Z", repos: {}, iceboxed: { since: "2026-01-03T00:00:00.000Z", reason: "blocked", blocked: { on: { ws: "ws1" } } } },
  },
};

const reviewRows: { ws: string; summary: string; since: string; claims: string[]; iceboxed: boolean; risks: { repo: string; file: string; lines: [number, number]; why: string }[] }[] = [{ ws: "ws1", summary: "ready", since: "2026-01-04T00:00:00.000Z", claims: ["app:feat/1-x"], iceboxed: false, risks: [{ repo: "app", file: "src/a.ts", lines: [3, 9], why: "locking" }] }];

/** What the fixtures were built from, so a test can serve the same data through the server's readers. */
export const GUI_SAMPLES = { at: AT, state, reviewRows, idle: [{ ws: "ws9", idleDays: 20 }], idleDays: 14 };


/** Fixture name (`<schema>.<case>`) to its frozen JSON. */
export function guiFixtures(): Record<string, JsonValue> {
  // SAFETY: each file is the JSON a model serializes to
  return Object.fromEntries(readdirSync(GUI_FIXTURES_DIR).toSorted().map((f) => [f.replace(/\.json$/, ""), JSON.parse(readFileSync(join(GUI_FIXTURES_DIR, f), "utf8")) as JsonValue]));
}
