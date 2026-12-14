/**
 * Times the TypeScript focused diff on the same synthetic diff the Rust bench reads.
 * `bun crates/ob-diff/examples/bench.ts <diff-out>` writes the diff to <diff-out> and prints the parse + analysis p50 in ms.
 */

import { analyze, parseDiff } from "../../../src/focused-diff";

const out = process.argv[2];

if (!out) throw new Error("usage: bench.ts <diff-out>");

const FILES = 58;
const lines: string[] = [];

for (let f = 0; f < FILES; f++) {
  const path = `src/mod${f}.ts`;
  const body: string[] = [];

  for (let h = 0; h < 5; h++) {
    body.push(` function f${h}() {`, `-  const a = {x:${h},y:2,};`, `+  const a = { x: ${h}, y: 2 };`, "   keep();", `-  // old note ${h}`, `+  // new note ${h}`, `-  return a.x + ${h};`, `+  return a.x - ${h};`);
  }

  body.push('-import { a } from "a";', '+import { b } from "b";');

  for (let i = 0; i < 40; i++) body.push(i % 7 === 0 ? `-  call${i}(${f});` : i % 7 === 1 ? `+  call${i}(${f + 1});` : `   ctx${i}();`);
  const old = body.filter((l) => l[0] !== "+").length;
  const now = body.filter((l) => l[0] !== "-").length;
  lines.push(`diff --git a/${path} b/${path}`, "index 111..222 100644", `--- a/${path}`, `+++ b/${path}`, `@@ -1,${old} +1,${now} @@`, ...body);
}

const text = `${lines.join("\n")}\n`;

await Bun.write(out, text);

const times: number[] = [];

for (let i = 0; i < 200; i++) {
  const t = performance.now();
  analyze(parseDiff(text));
  times.push(performance.now() - t);
}

times.sort((a, b) => a - b);

console.log(`ts lines=${lines.length} p50_ms=${times[100]?.toFixed(3)} p95_ms=${times[190]?.toFixed(3)}`);
