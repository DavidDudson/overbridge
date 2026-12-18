/**
 * The GUI view models the TypeScript server still builds (`stats`, `review`); `ob view` builds the rest (`crates/ob-view`). The shapes are the Rust types of
 * `crates/ob-proto/src/gui.rs` (schemas in `proto/schemas/gui-*.schema.json`, fixtures in `proto/fixtures/gui`).
 * Pure and type-only imports: no I/O, so the hook and the guard never load more because of it.
 */

/** Bumped when a model field is renamed, removed or retyped; a new field keeps it. */
export const GUI_SCHEMA_VERSION = 1;

export type GuiCompat = "match" | "server-newer" | "server-older";

/** What a client built for `GUI_SCHEMA_VERSION` makes of the version in a server's first event. */
export const guiCompat = (server: number): GuiCompat => (server === GUI_SCHEMA_VERSION ? "match" : server > GUI_SCHEMA_VERSION ? "server-newer" : "server-older");

/** The first frame of every event stream: the schema version, before any `changed`. */
export const helloFrame = (): string => `event: hello\ndata: ${JSON.stringify({ schemaVersion: GUI_SCHEMA_VERSION })}\n\n`;
