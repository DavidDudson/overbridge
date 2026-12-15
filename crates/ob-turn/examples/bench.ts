/**
 * The TypeScript original of `examples/snapshot.rs`: p50 and p95 of `worktreeTree` over a worktree.
 * `bun crates/ob-turn/examples/bench.ts <worktree> [runs]`
 */
import { worktreeTree } from "../../../src/turn-snapshot";

const dir = process.argv[2];
const runs = Number(process.argv[3] ?? 30);

if (!dir) throw new Error("usage: bench.ts <worktree> [runs]");

let tree: string | undefined;
const ms: number[] = [];

for (let i = 0; i < runs; i++) {
  const start = performance.now();

  tree = worktreeTree(dir);
  ms.push(performance.now() - start);
}

ms.sort((a, b) => a - b);

console.log(`typescript  p50_ms=${ms[Math.floor(runs / 2)]!.toFixed(1).padStart(8)} p95_ms=${ms[Math.floor((runs * 95) / 100)]!.toFixed(1).padStart(8)} tree=${tree}`);
