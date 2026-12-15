/**
 * `just bench-hooks` (options in the justfile): wall time in ms from spawn to exit of the hook commands over the
 * payload corpus, arms A and B alternating run after run. With the same build on both arms the b-a gap is the noise
 * floor. `--wrapper` adds a row timing the installed launcher against `--a` on `--help`, so the gap is what the
 * wrapper costs before Bun starts.
 */
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CORPUS, renderTable, schedule, summarize, type Arm, type Payload, type Row, type Temp } from "./bench-hooks-lib";

const WARMUP = 5;

const flag = (name: string, fallback: string) => {
  const i = Bun.argv.indexOf(`--${name}`);

  return i === -1 ? fallback : (Bun.argv[i + 1] ?? fallback);
};

const N = Number(flag("n", "500"));
const CLI = ["bun", join(import.meta.dir, "..", "src", "cli.ts")].join(" ");
const COMMANDS: Record<Arm, string[]> = { a: flag("a", CLI).split(" "), b: flag("b", CLI).split(" ") };
const ONLY = flag("only", "");
const isTemp = (t: string): t is Temp => t === "cold" || t === "warm";
const TEMPS = flag("temps", "cold,warm").split(",");
const badTemp = TEMPS.find((t) => !isTemp(t));

if (badTemp !== undefined) throw new Error(`--temps takes cold and warm, not ${badTemp}`);

/** A run that takes longer than this is a hung hook, not a slow one. */
const RUN_TIMEOUT_MS = 30_000;

/** Exit codes a hook may end with: 0, and 2 when the guard blocks the call. */
const OK_EXITS = [0, 2];

const envFor = (root: string) => ({
  ...Bun.env,
  OVERBRIDGE_ROOT: root,
  OVERBRIDGE_NAME: "ws1",
  XDG_CACHE_HOME: join(root, "cache"),
  OVERBRIDGE_BG_SESSION: "parent",
});

const freshRoot = () => {
  const root = mkdtempSync(join(tmpdir(), "bench-hooks-"));
  mkdirSync(join(root, ".overbridge"), { recursive: true });

  return root;
};

/** Wall time in ms of one spawn: `argv` with `stdin` text, to exit. */
async function timeOnce(argv: string[], stdin: string, root: string): Promise<number> {
  const start = performance.now();
  const proc = Bun.spawn({ cmd: argv, env: envFor(root), stdin: new Blob([stdin]), stdout: "ignore", stderr: "ignore", timeout: RUN_TIMEOUT_MS });
  const code = await proc.exited;
  const elapsed = performance.now() - start;

  if (!OK_EXITS.includes(code)) throw new Error(`${argv.join(" ")} exited ${code} after ${elapsed.toFixed(0)} ms: a failed run is not a latency`);

  return elapsed;
}

async function measure(id: string, temp: Temp, argvFor: (arm: Arm) => string[], stdin: string): Promise<Row> {
  const warmRoot = temp === "warm" ? freshRoot() : undefined;
  const samples: Record<Arm, number[]> = { a: [], b: [] };

  try {
    if (warmRoot) for (let i = 0; i < WARMUP; i++) await timeOnce(argvFor("a"), stdin, warmRoot);

    for (const arm of schedule(N)) {
      const root = warmRoot ?? freshRoot();
      samples[arm].push(await timeOnce(argvFor(arm), stdin, root));

      if (!warmRoot) rmSync(root, { recursive: true, force: true });
    }
  } finally {
    if (warmRoot) rmSync(warmRoot, { recursive: true, force: true });
  }

  return { id, temp, a: summarize(samples.a), b: summarize(samples.b) };
}

const wanted = (p: Payload) => ONLY === "" || ONLY.split(",").includes(p.id);
const rows: Row[] = [];

for (const payload of CORPUS.filter(wanted)) {
  for (const temp of TEMPS.filter(isTemp)) {
    const sub = payload.command === "guard" ? ["guard", "--record"] : payload.command === "agent-gate" ? ["agent-gate"] : ["hook"];
    rows.push(await measure(payload.id, temp, (arm) => [...COMMANDS[arm], ...sub], JSON.stringify(payload.input)));
  }
}

const wrapper = flag("wrapper", "");

if (wrapper) rows.push(await measure("wrapper", "warm", (arm) => (arm === "a" ? [...COMMANDS.a, "--help"] : [wrapper, "--help"]), ""));

console.log(Bun.argv.includes("--table") ? renderTable(rows) : JSON.stringify({ n: N, a: COMMANDS.a.join(" "), b: COMMANDS.b.join(" "), rows }, null, 2));
