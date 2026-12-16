/**
 * Warm `pr status` of the TypeScript server, the "before" figure for `crates/ob-gh/tests/perf.rs` (`warm_pr_status_latency`):
 * the stored bundle read from disk, judged fresh, turned into a status and printed. Run: `bun tools/bench-pr-status.ts`.
 */
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isFresh, type PrContext } from "../src/pr-context";
import { listStored, readStored } from "../src/pr-context-run";
import { writeJsonAtomic } from "../src/progress-facts";
import { statusOf, WatchState } from "../src/pr-status";

interface Fixtures {
  cases: { name: string; bundle: PrContext }[];
}

// SAFETY: the file is the frozen crates/ob-gh/tests/fixtures/pr-context.json, with exactly this shape
const fixtures = JSON.parse(await Bun.file(import.meta.dir + "/../crates/ob-gh/tests/fixtures/pr-context.json").text()) as Fixtures;
const bundle = fixtures.cases.find((c) => c.name === "bot threads")?.bundle;

if (!bundle) throw new Error("fixture missing");


const meta = mkdtempSync(join(tmpdir(), "bench-pr-status-"));

writeJsonAtomic(join(meta, "pr-context", "o-r-5.json"), bundle);

const times: number[] = [];

for (let i = 0; i < 3000; i++) {
  const t = process.hrtime.bigint();
  const held = readStored(meta, "o/r", 5);

  if (!held || !isFresh(held, undefined, false, held.builtAt + 1000)) throw new Error("not fresh");

  const out = JSON.stringify(statusOf(held, { repo: "ob", gates: /^gate/i, rerunsSpent: () => 0, watch: WatchState.None, fresh: false, ageMs: 1000 }));

  if (!out.includes("resolve-feedback")) throw new Error("wrong status");

  times.push(Number(process.hrtime.bigint() - t));
}


times.sort((a, b) => a - b);

const at = (p: number) => Math.round((times[Math.floor(((times.length - 1) * p) / 100)] ?? 0) / 1000);

console.log("warm pr status (read, fresh, status, print): p50 " + at(50) + " us, p99 " + at(99) + " us");

console.log("stored bundles listed: " + listStored(meta, "o/r").length);
