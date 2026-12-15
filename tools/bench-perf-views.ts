// Before/after for perf.json: TypeScript's computeViews against `ob-history perf` over 7+ days of seeded history.
// Run: TZ=UTC bun tools/bench-perf-views.ts [workspaces=25] [turns=600] [runs=7]   (needs `cargo build --release -p ob-history`)
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileStore, type HistoryRecord } from "../src/history";
import { computeViews, type ViewDeps } from "../src/history-report";
import { gapMsFor, readSeries } from "../src/usage-stats";
import { DAY, errors, NOW, PRICES, usageStore, workspace } from "./perf-golden-gen";

const [wsCount = 25, turns = 600, runs = 7] = process.argv.slice(2).map(Number);
const bin = process.env.OVERBRIDGE_OB_HISTORY || join(import.meta.dir, "..", "target", "release", "ob-history");
const meta = mkdtempSync(join(tmpdir(), "perf-bench-"));

try {
  const history = fileStore(join(meta, "history"), 1e10);
  const usage = fileStore(join(meta, "usage-history"), 1e10);
  const errs = fileStore(join(meta, "engine-errors"));

  for (let i = 0; i < wsCount; i++) for (const rec of workspace("ws-" + i, NOW - 8 * DAY, turns, i % 3 === 0)) history.append("ws-" + i, rec as unknown as HistoryRecord);

  for (const [key, recs] of Object.entries(usageStore())) for (const rec of recs) usage.append(key, rec);

  for (const e of errors()) errs.append("@engine", e);
  const deps = { prices: PRICES, links: {}, maxParallel: 3, utcOffsetMinutes: 0, usageGapMs: gapMsFor(60), idleDays: 7, claims: [] };
  const depsFile = join(meta, "deps.json");
  writeFileSync(depsFile, JSON.stringify(deps));
  const viewDeps: ViewDeps = { prices: PRICES, maxParallel: 3, hourOf: (ms) => new Date(ms).getUTCHours(), usage: { series: () => readSeries(usage), gapMs: deps.usageGapMs }, errors: () => errs.read("@engine") };
  const median = (xs: number[]) => xs.toSorted((a, b) => a - b)[Math.floor(xs.length / 2)]!;
  const time = (f: () => void) => {
    const t = performance.now();
    f();

    return performance.now() - t;
  };
  let tsText = "";
  const ts = Array.from({ length: runs }, () => time(() => (tsText = JSON.stringify({ at: NOW, windows: computeViews(history, NOW, viewDeps), idle: [], idleDays: 7 }))));
  const out = join(meta, "perf.json");
  const rs = Array.from({ length: runs }, () => time(() => {
    const r = Bun.spawnSync({ cmd: [bin, "perf", "--meta", meta, "--deps", depsFile, "--now-ms", String(NOW), "--out", out], stdout: "ignore", stderr: "inherit" });

    if (r.exitCode !== 0) throw new Error("ob-history perf exited " + r.exitCode);
  }));
  const files = wsCount + " workspaces, " + turns + " turns each, " + (Number(Bun.spawnSync({ cmd: ["du", "-sk", join(meta, "history")] }).stdout.toString().split("\t")[0]) / 1024).toFixed(1) + " MB of history";
  console.log(files);
  console.log("TypeScript computeViews  p50 " + median(ts).toFixed(0) + " ms   (min " + Math.min(...ts).toFixed(0) + ")");
  console.log("Rust ob-history perf     p50 " + median(rs).toFixed(0) + " ms   (min " + Math.min(...rs).toFixed(0) + ", includes process start and the write)");
  console.log("runs ms  ts: " + ts.map((x) => x.toFixed(0)).join(" / ") + "   rust: " + rs.map((x) => x.toFixed(0)).join(" / "));
  console.log("bytes equal: " + (readFileSync(out, "utf8") === tsText) + "  (" + tsText.length + " bytes)");
  process.exitCode = median(rs) < 200 ? 0 : 1;
} finally {
  rmSync(meta, { recursive: true, force: true });
}
