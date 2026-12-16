/**
 * Where the golden fixtures for the Rust port live: each file in `proto/fixtures` holds one input and what the TypeScript
 * implementation did with it, frozen when that implementation was removed or its fixtures were last recorded. The Rust crates
 * replay them, and a change to a rule edits the JSON by hand with its test.
 */
import { join } from "node:path";

export const FIXTURES_DIR = join(import.meta.dir, "..", "proto", "fixtures");
