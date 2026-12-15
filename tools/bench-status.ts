/**
 * `just bench-status`: wall time in ms from spawn to exit of `status` on the real workspace root, the TypeScript CLI
 * and the `ob` binary alternating run after run. Every run's stdout is compared with the first TypeScript run,
 * so a fast wrong answer fails instead of winning.
 *
 *   just bench-status --ts "bun src/cli.ts" --ob target/release/ob --n 100 [--args "status --all"]
 */
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const flag = (name: string, fallback: string) => {
  const i = Bun.argv.indexOf(`--${name}`);

  return i === -1 ? fallback : (Bun.argv[i + 1] ?? fallback);
};

const N = Number(flag("n", "100"));
const WARMUP = 5;

/** A run that takes longer than this is hung, not slow. */
const RUN_TIMEOUT_MS = 30_000;

const ARGS = flag("args", Number(flag("synthetic", "0")) > 0 ? "status --all" : "status").split(" ");
const ARMS = { ts: flag("ts", "overbridge").split(" "), ob: flag("ob", "target/release/ob").split(" ") };

type Arm = keyof typeof ARMS;

const REAL_ROOT = Bun.env.OVERBRIDGE_ROOT ?? "";

/**
 * A root that mirrors the real one (same workspaces, same state, same bare repos) with `rust.cli: on`, so `ob` answers
 * natively and the real root config stays untouched. The TypeScript arm reads the real root.
 */
function rustOnRoot(skip: string[] = []): string {
  const root = mkdtempSync(join(tmpdir(), "bench-status-"));
  const config = readFileSync(join(REAL_ROOT, "config.yml"), "utf8");

  if (/^rust:/m.test(config)) throw new Error("the root config already has a rust: block; set rust.cli: on there and pass --same-root");

  writeFileSync(join(root, "config.yml"), `${config}\nrust:\n  cli: on\n`);

  for (const entry of readdirSync(REAL_ROOT)) {
    if (entry !== "config.yml" && !skip.includes(entry)) symlinkSync(join(REAL_ROOT, entry), join(root, entry));
  }

  return root;
}

/**
 * `--synthetic N`: both arms read a root of N workspaces, each a link to this checkout's worktree under the first
 * workspace's claim, so the git work per row is a real worktree's and the row count is the variable.
 */
function syntheticRoot(count: number): string {
  const root = rustOnRoot([".overbridge"]);
  const meta = join(root, ".overbridge");
  const real = join(REAL_ROOT, ".overbridge");
  const state = JSON.parse(readFileSync(join(real, "state.json"), "utf8"));
  const name = Object.keys(state.workspaces).find((w) => Object.keys(state.workspaces[w].repos ?? {}).length > 0) ?? "";
  const template = state.workspaces[name];
  const repo = Object.keys(template.repos)[0] ?? "";
  const worktree = join(REAL_ROOT, name, repo);

  mkdirSync(meta);

  for (const entry of readdirSync(real)) {
    if (entry !== "state.json") symlinkSync(join(real, entry), join(meta, entry));
  }

  state.workspaces = {};

  for (let i = 1; i <= count; i++) {
    const ws = `bench${i}`;

    state.workspaces[ws] = template;
    mkdirSync(join(root, ws));
    symlinkSync(worktree, join(root, ws, repo));
  }

  writeFileSync(join(meta, "state.json"), JSON.stringify(state));

  return root;
}

const SYNTHETIC = Number(flag("synthetic", "0"));
const OB_ROOT = SYNTHETIC > 0 ? syntheticRoot(SYNTHETIC) : Bun.argv.includes("--same-root") ? REAL_ROOT : rustOnRoot();

const envFor = (arm: Arm) =>
  SYNTHETIC > 0 ? { ...Bun.env, OVERBRIDGE_ROOT: OB_ROOT, OVERBRIDGE_NAME: undefined } : arm === "ob" ? { ...Bun.env, OVERBRIDGE_ROOT: OB_ROOT } : Bun.env;

async function once(arm: Arm): Promise<{ ms: number; out: string }> {
  const start = performance.now();
  const proc = Bun.spawn({ cmd: [...ARMS[arm], ...ARGS], env: envFor(arm), stdout: "pipe", stderr: "pipe", timeout: RUN_TIMEOUT_MS });
  const [out, err] = await Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text()]);
  const code = await proc.exited;
  const ms = performance.now() - start;

  if (code !== 0) throw new Error(`${ARMS[arm].join(" ")} exited ${code}: a failed run is not a latency: ${err.trim().slice(0, 300)}`);

  return { ms, out };
}

const pct = (xs: number[], p: number) => {
  const s = [...xs].sort((a, b) => a - b);

  return s[Math.min(s.length - 1, Math.floor((p / 100) * s.length))] ?? 0;
};

const times: Record<Arm, number[]> = { ts: [], ob: [] };
const first: Partial<Record<Arm, string>> = {};
let same = true;

for (let i = 0; i < WARMUP + N; i++) {
  for (const arm of ["ts", "ob"] as const) {
    const r = await once(arm);

    first[arm] ??= r.out;

    if (r.out !== first.ts) same = false;

    if (i >= WARMUP) times[arm].push(r.ms);
  }
}

function report(): void {
  console.log(`args: ${ARGS.join(" ")}  n=${N}  workspaces: ${SYNTHETIC > 0 ? SYNTHETIC : "real root"}  same output: ${same}`);
  console.log("| arm | p50 ms | p95 ms | max ms |");
  console.log("| --- | ---: | ---: | ---: |");

  for (const arm of ["ts", "ob"] as const) {
    const t = times[arm];

    console.log(`| ${arm} | ${pct(t, 50).toFixed(1)} | ${pct(t, 95).toFixed(1)} | ${Math.max(...t).toFixed(1)} |`);
  }
}

report();

if (!same) process.exitCode = 1;
