// The TypeScript writer for crates/ob-fs/tests/interop.rs: N locked state updates and N jsonl appends,
// through the real withState and appendFileSync, while a Rust writer does the same to the same files.
// Usage: OVERBRIDGE_ROOT=<root> bun tools/fs-hammer.ts <count>
import { appendFileSync } from "node:fs";
import { join } from "node:path";
import { metaDir } from "../src/paths";
import { type State, withState } from "../src/state";

const count = Number(process.argv[2]);

if (!Number.isInteger(count) || count < 1) throw new Error("usage: bun tools/fs-hammer.ts <count>");

const log = join(metaDir(), "hammer.jsonl");

for (let i = 0; i < count; i++) {
  withState((s) => {
    // SAFETY: State has no `hammer` key; this key belongs to the interop test alone and nothing else reads it
    const bag = s as State & { hammer?: Record<string, number> };
    const counts = (bag.hammer ??= {});
    counts.ts = (counts.ts ?? 0) + 1;
  });
  appendFileSync(log, `${JSON.stringify({ w: "ts", i })}\n`, { mode: 0o600 });
}
