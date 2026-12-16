// Before/after for `overbridge history`: the TypeScript command against `ob-history` over 7+ days of seeded history, one row per --by view.
// Both are spawned per call, as the MCP server and the CLI do. Exit 1 when a view is under 10x faster or Rust takes over 30 ms.
// Run: TZ=UTC bun tools/bench-history-views.ts [workspaces=25] [turns=600] [runs=5]   (needs `cargo build --release -p ob-history`)
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileStore } from "../src/history";
import { asRecord, DAY, errors, NOW, usageStore, workspace } from "./perf-golden-gen";

const [wsCount = 25, turns = 600, runs = 5] = process.argv.slice(2).map(Number);
const bin = process.env.OVERBRIDGE_OB_HISTORY || join(import.meta.dir, "..", "target", "release", "ob-history");
const cli = join(import.meta.dir, "..", "src", "cli.ts");
const root = mkdtempSync(join(tmpdir(), "history-bench-"));
const meta = join(root, ".overbridge");

const VIEWS: string[][] = [[], ["--by", "total"], ["--by", "commands"], ["--by", "repo"], ["--by", "calls"], ["--by", "patterns"], ["--by", "output"], ["--by", "retries"], ["--by", "repl"], ["--by", "chains"], ["--by", "failures"], ["--by", "scripts"], ["--by", "gates"], ["--by", "cache"], ["--by", "blocked"], ["--by", "context"], ["--by", "queue"], ["--by", "denials"], ["--by", "errors"], ["--by", "skills"], ["--by", "jobs"], ["--by", "hooks"], ["--by", "prs"], ["--by", "usage"], ["--by", "machine"], ["--by", "reviews"]];

const median = (xs: number[]) => xs.toSorted((a, b) => a - b)[Math.floor(xs.length / 2)]!;

function time(cmd: string[], okExit: number[]): number {
  const t = performance.now();
  const r = Bun.spawnSync({ cmd, env: { ...process.env, OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: "", TZ: "UTC" }, stdout: "ignore", stderr: "pipe" });

  if (!okExit.includes(r.exitCode)) throw new Error(cmd.join(" ") + " exited " + r.exitCode + ": " + r.stderr.toString().slice(0, 300));

  return performance.now() - t;
}

try {
  mkdirSync(meta, { recursive: true });
  const history = fileStore(join(meta, "history"), 1e10);
  const usage = fileStore(join(meta, "usage-history"), 1e10);
  const errs = fileStore(join(meta, "engine-errors"));

  for (let i = 0; i < wsCount; i++) for (const rec of workspace("ws-" + i, NOW - 8 * DAY, turns, i % 3 === 0)) history.append("ws-" + i, asRecord(rec));

  for (const [key, recs] of Object.entries(usageStore())) for (const rec of recs) usage.append(key, rec);

  for (const e of errors()) errs.append("@engine", e);

  let worst = Infinity;
  let slowest = 0;

  console.log("view".padEnd(18), "ts ms".padStart(8), "rust ms".padStart(8), "ratio".padStart(7));

  for (const args of VIEWS) {
    const ts = median(Array.from({ length: runs }, () => time([process.execPath, cli, "history", ...args], [0, 1])));
    const rs = median(Array.from({ length: runs }, () => time([bin, "--meta", meta, ...args], [0])));
    const ratio = ts / rs;

    worst = Math.min(worst, ratio);
    slowest = Math.max(slowest, rs);
    console.log((args.join(" ") || "(summary)").padEnd(18), ts.toFixed(0).padStart(8), rs.toFixed(1).padStart(8), (ratio.toFixed(0) + "x").padStart(7));
  }

  console.log("slowest Rust view " + slowest.toFixed(1) + " ms, smallest ratio " + worst.toFixed(0) + "x");
  process.exitCode = worst >= 10 && slowest < 30 ? 0 : 1;
} finally {
  rmSync(root, { recursive: true, force: true });
}
