// Before/after for the front ends of `overbridge history` over 7+ days of seeded history (the data of bench-history-views.ts):
//   cli  the TypeScript CLI against `ob history` (rust.cli on), one process per call
//   mcp  22 `history` tool calls through one long-lived `ob mcp`: the TypeScript child per call (OVERBRIDGE_MCP_NATIVE empty) against served in process
// Exit 1 when a CLI view is under 10x faster, or the MCP average is 30 ms or more.
// Run: TZ=UTC bun tools/bench-history-front.ts [workspaces=4] [turns=40] [runs=5]   (needs `cargo build --release -p ob`)
// The defaults are the size of the golden fixture set. `25 600` is 26 MB: parse time then dominates startup and the CLI ratio is 3-7x.
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileStore } from "../src/history";
import { asRecord, DAY, errors, NOW, usageStore, workspace } from "./perf-golden-gen";

const [wsCount = 4, turns = 40, runs = 5] = process.argv.slice(2).map(Number);
const ob = process.env.OVERBRIDGE_OB || join(import.meta.dir, "..", "target", "release", "ob");
const cli = join(import.meta.dir, "..", "src", "cli.ts");
const root = mkdtempSync(join(tmpdir(), "history-front-"));
const meta = join(root, ".overbridge");
const ts = join(root, "overbridge-ts");

const CLI_VIEWS: string[][] = [[], ["--by", "total"], ["--by", "commands"], ["--by", "repo"], ["--by", "calls"], ["--by", "patterns"], ["--by", "output"], ["--by", "retries"], ["--by", "repl"], ["--by", "chains"], ["--by", "failures"], ["--by", "scripts"], ["--by", "gates"], ["--by", "cache"], ["--by", "blocked"], ["--by", "context"], ["--by", "queue"], ["--by", "denials"], ["--by", "errors"], ["--by", "skills"], ["--by", "jobs"], ["--by", "hooks"], ["--by", "prs"], ["--by", "reviews"], ["--by", "usage"], ["--by", "machine"], ["--idle"]];

// what the MCP tool sends: a view, the window, json
const MCP_CALLS: Record<string, string | number | boolean>[] = [
  ...["commands", "total", "repo", "calls", "patterns", "output", "retries", "repl", "chains", "failures", "scripts", "gates", "cache", "blocked", "context", "queue", "denials", "errors", "skills", "jobs", "hooks"].map((by) => ({ by, hours: 24 })),
  { by: "commands", hours: 168, json: true },
];

const env = { ...process.env, OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: "", OVERBRIDGE_TAB: "", TZ: "UTC", OVERBRIDGE_TS: ts };
const median = (xs: number[]) => xs.toSorted((a, b) => a - b)[Math.floor(xs.length / 2)]!;

function time(cmd: string[]): number {
  const t = performance.now();
  const r = Bun.spawnSync({ cmd, env, stdout: "ignore", stderr: "pipe" });

  if (r.exitCode !== 0 && r.exitCode !== 1) throw new Error(cmd.join(" ") + " exited " + r.exitCode + ": " + r.stderr.toString().slice(0, 300));

  return performance.now() - t;
}

async function mcp(native: string): Promise<number[]> {
  const proc = Bun.spawn([ob, "mcp"], { env: { ...env, OVERBRIDGE_MCP_NATIVE: native }, stdin: "pipe", stdout: "pipe", stderr: "ignore" });

  const lines = (async function* () {
    const dec = new TextDecoder();
    let buf = "";

    for await (const chunk of proc.stdout) {
      buf += dec.decode(chunk);

      for (let i = buf.indexOf("\n"); i >= 0; i = buf.indexOf("\n")) {
        yield buf.slice(0, i);
        buf = buf.slice(i + 1);
      }
    }
  })();

  const call = async (id: number, args: Record<string, string | number | boolean>) => {
    const t = performance.now();
    proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method: "tools/call", params: { name: "history", arguments: args } }) + "\n");
    proc.stdin.flush();
    const { value } = await lines.next();
    // SAFETY: the generator yields the lines the server wrote, each a JSON-RPC reply string.
    const reply = JSON.parse(value as string);

    if (reply.result?.isError) throw new Error("history " + JSON.stringify(args) + ": " + JSON.stringify(reply.result.content).slice(0, 300));

    return performance.now() - t;
  };

  await call(0, { by: "hooks", hours: 24 });
  const out: number[] = [];

  for (const [i, args] of MCP_CALLS.entries()) out.push(await call(i + 1, args));
  proc.stdin.end();
  await proc.exited;

  return out;
}

try {
  mkdirSync(meta, { recursive: true });
  writeFileSync(join(root, "config.yml"), "version: 1\nrust:\n  cli: on\n");
  writeFileSync(ts, `#!/bin/sh\nexec '${process.execPath}' '${cli}' "$@"\n`);
  chmodSync(ts, 0o755);
  const history = fileStore(join(meta, "history"), 1e10);
  const usage = fileStore(join(meta, "usage-history"), 1e10);
  const errs = fileStore(join(meta, "engine-errors"));

  for (let i = 0; i < wsCount; i++) for (const rec of workspace("ws-" + i, NOW - 8 * DAY, turns, i % 3 === 0)) history.append("ws-" + i, asRecord(rec));

  // every workspace holds a claim, so --idle reads state.json as a live meta dir does
  writeFileSync(join(meta, "state.json"), JSON.stringify({ version: 1, workspaces: Object.fromEntries(Array.from({ length: wsCount }, (_, i) => ["ws-" + i, { created: new Date(NOW - 9 * DAY).toISOString(), repos: { overbridge: { branch: "feat/x" } } }])) }));

  for (const [key, recs] of Object.entries(usageStore())) for (const rec of recs) usage.append(key, rec);

  for (const e of errors()) errs.append("@engine", e);

  let worst = Infinity;

  console.log("cli view".padEnd(18), "ts ms".padStart(8), "ob ms".padStart(8), "ratio".padStart(7));

  for (const args of CLI_VIEWS) {
    const t = median(Array.from({ length: runs }, () => time([process.execPath, cli, "history", ...args])));
    const r = median(Array.from({ length: runs }, () => time([ob, "history", ...args])));

    worst = Math.min(worst, t / r);
    console.log((args.join(" ") || "(summary)").padEnd(18), t.toFixed(0).padStart(8), r.toFixed(1).padStart(8), ((t / r).toFixed(0) + "x").padStart(7));
  }

  const avg = (xs: number[]) => xs.reduce((a, b) => a + b, 0) / xs.length;
  const child = await mcp("");
  const native = await mcp("history");

  console.log("\nmcp, " + MCP_CALLS.length + " history calls: TypeScript child avg " + avg(child).toFixed(1) + " ms (total " + child.reduce((a, b) => a + b, 0).toFixed(0) + "), in process avg " + avg(native).toFixed(1) + " ms (p50 " + median(native).toFixed(1) + ", max " + Math.max(...native).toFixed(1) + ")");
  console.log("smallest CLI ratio over every view " + worst.toFixed(0) + "x");
  process.exitCode = worst >= 10 && avg(native) < 30 ? 0 : 1;
} finally {
  rmSync(root, { recursive: true, force: true });
}
