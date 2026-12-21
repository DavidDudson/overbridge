import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { JsonObject } from "../../src/json";

/** Write the state file the Rust hook would have written, so a reader test starts from a known record. */
export function seedState(meta: string, ws: string, record: JsonObject): void {
  mkdirSync(join(meta, "agent"), { recursive: true });
  writeFileSync(join(meta, "agent", `${ws}.json`), JSON.stringify(record));
}
