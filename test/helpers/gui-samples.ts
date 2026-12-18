/**
 * Synthetic inputs (no real prompt, command or repo text) the GUI tests serve through the server's readers, and the frozen
 * view-model fixtures in `proto/fixtures/gui`: hand-edited source of truth. `test/gui-model.test.ts` and `test/gui-views.test.ts` hold
 * the TypeScript builders (`stats`, `review`) to them, and `crates/ob-proto/tests/gui.rs` and `crates/ob-view/tests/golden.rs` hold the Rust ones.
 */
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { FindingsStats, StatsRow } from "../../src/findings";
import type { JsonValue } from "../../src/json";
import type { LocalReviewRow } from "../../src/local-review";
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

const row = (key: string, n: number): StatsRow => ({ key, findings: 4 * n, actioned: 2 * n, notActioned: n, pending: n, byReason: n > 0 ? { "incorrect-claim": n } : {}, overlapping: n, unique: 3 * n, ignored: 0, noise: n, decided: 3 * n, uniqueActioned: n });

const findings: FindingsStats = {
  total: 8,
  crossSource: 2,
  sources: [row("panel", 1), row("copilot", 1)],
  reviewers: [row("persona-a", 1)],
  categories: [row("correctness", 1)],
  matrix: { sources: ["panel", "copilot"], cells: [[4, 2], [2, 4]] },
  sets: [{ key: "copilot+panel", issues: 2 }],
  reasons: [{ reason: "incorrect-claim", n: 1 }],
};

const reviewRows: LocalReviewRow[] = [{ ws: "ws1", summary: "ready", since: "2026-01-04T00:00:00.000Z", claims: ["app:feat/1-x"], iceboxed: false, risks: [{ repo: "app", file: "src/a.ts", lines: [3, 9], why: "locking" }] }];

/** What the fixtures were built from, so a test can serve the same data through the server's readers. */
export const GUI_SAMPLES = { at: AT, state, findings, reviewRows, idle: [{ ws: "ws9", idleDays: 20 }], idleDays: 14 };


/** Fixture name (`<schema>.<case>`) to its frozen JSON. */
export function guiFixtures(): Record<string, JsonValue> {
  // SAFETY: each file is the JSON a model serializes to
  return Object.fromEntries(readdirSync(GUI_FIXTURES_DIR).toSorted().map((f) => [f.replace(/\.json$/, ""), JSON.parse(readFileSync(join(GUI_FIXTURES_DIR, f), "utf8")) as JsonValue]));
}
