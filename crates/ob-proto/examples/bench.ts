// Parse and write back the same 500-workspace state.json, untyped: `bun crates/ob-proto/examples/bench.ts`.
import { readFileSync } from "node:fs";
import { join } from "node:path";

const WORKSPACES = 500;
const ROUNDS = 200;

const state = JSON.parse(readFileSync(join(import.meta.dir, "../../../proto/fixtures/state/full.json"), "utf8"));
const seed = state.workspaces["ENG-1"];

for (let i = 0; i < WORKSPACES; i++) state.workspaces[`ws-${i}`] = seed;

const text = JSON.stringify(state, null, 2);
const start = performance.now();
let bytes = 0;

for (let i = 0; i < ROUNDS; i++) bytes = JSON.stringify(JSON.parse(text), null, 2).length;

console.log(`bun untyped parse + write back: ${((performance.now() - start) / ROUNDS).toFixed(2)} ms for ${bytes} bytes`);
