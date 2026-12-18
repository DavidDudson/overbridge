/**
 * The GUI view models the TypeScript server still builds (`stats`, `review`); `ob view` builds the rest (`crates/ob-view`). The shapes are the Rust types of
 * `crates/ob-proto/src/gui.rs` (schemas in `proto/schemas/gui-*.schema.json`, fixtures in `proto/fixtures/gui`).
 * Pure and type-only imports: no I/O, so the hook and the guard never load more because of it.
 */
import type { FindingsStats } from "./findings";
import type { IdleWorkspace } from "./idle-workspaces";
import type { LocalReviewRow } from "./local-review";

/** Bumped when a model field is renamed, removed or retyped; a new field keeps it. */
export const GUI_SCHEMA_VERSION = 1;

export type GuiCompat = "match" | "server-newer" | "server-older";

/** What a client built for `GUI_SCHEMA_VERSION` makes of the version in a server's first event. */
export const guiCompat = (server: number): GuiCompat => (server === GUI_SCHEMA_VERSION ? "match" : server > GUI_SCHEMA_VERSION ? "server-newer" : "server-older");

/** The first frame of every event stream: the schema version, before any `changed`. */
export const helloFrame = (): string => `event: hello\ndata: ${JSON.stringify({ schemaVersion: GUI_SCHEMA_VERSION })}\n\n`;

export const statsModel = (at: number, idleDays: number, idle: readonly IdleWorkspace[], findings: FindingsStats) => ({
  at,
  idleDays,
  idle: idle.map((w) => ({ ws: w.ws, idleDays: w.idleDays })),
  findings: { total: findings.total, crossSource: findings.crossSource, sources: findings.sources, reviewers: findings.reviewers, categories: findings.categories, reasons: findings.reasons },
});

export const reviewModel = (rows: readonly LocalReviewRow[]) => ({
  rows: rows.map((r) => ({ ws: r.ws, summary: r.summary, since: r.since, claims: r.claims, iceboxed: r.iceboxed, risks: r.risks })),
});
