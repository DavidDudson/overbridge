// The "before" numbers for crates/ob-fs/examples/bench.rs: the TypeScript primitives on the same three jobs.
// Usage: bun tools/fs-bench.ts [updates] [appends] [reads]  (prints one JSON line of milliseconds)
import { appendFileSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cachedRead } from "../src/gauge";
import { withState } from "../src/state";
import type { Json } from "../src/util";

const [updates = 10_000, appends = 10_000, reads = 100_000] = process.argv.slice(2).map(Number);
const root = mkdtempSync(join(tmpdir(), "fs-bench-"));

process.env.OVERBRIDGE_ROOT = root;

const timed = (job: () => void): number => {
  const start = performance.now();

  job();

  return Math.round((performance.now() - start) * 10) / 10;
};

const lockedUpdatesMs = timed(() => {
  for (let i = 0; i < updates; i++) withState((s) => void (s.workspaces = s.workspaces ?? {}));
});

const log = join(root, "bench.jsonl");

const appendsMs = timed(() => {
  for (let i = 0; i < appends; i++) appendFileSync(log, `${JSON.stringify({ w: "ts", i })}\n`, { mode: 0o600 });
});

const cached = join(root, "cached.json");

writeFileSync(cached, JSON.stringify({ at: 1 }));

const parse = (raw: Json): Json => raw;

const cachedReadsMs = timed(() => {
  for (let i = 0; i < reads; i++) cachedRead(cached, parse);
});

console.log(JSON.stringify({ lang: "ts", updates, appends, reads, lockedUpdatesMs, appendsMs, cachedReadsMs }));
