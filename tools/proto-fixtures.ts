/**
 * Where the golden fixtures live: each file in `proto/fixtures` holds one input and its expected output. The Rust crates
 * replay them, and a change to a rule edits the JSON by hand with its test.
 */
import { join } from "node:path";

export const FIXTURES_DIR = join(import.meta.dir, "..", "proto", "fixtures");
