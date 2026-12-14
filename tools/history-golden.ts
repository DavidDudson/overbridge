// Regenerates crates/ob-history/tests/golden: a seeded history fixture set and what the TypeScript
// `overbridge history --by hooks` prints over it. Run: bun tools/history-golden.ts
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

interface HookLine {
  kind: "hook";
  at: number;
  hook: string;
  event: string;
  ms: number;
  boot: number;
  stages: Record<string, number>;
  outcome: string;
  tool?: string;
}

const out = join(import.meta.dir, "..", "crates", "ob-history", "tests", "golden");
const WS = ["alpha", "beta-2", "gamma"];
const HOOKS = ["guard", "hook", "agent-gate"];
const EVENTS = ["PreToolUse", "PostToolUse", "UserPromptSubmit", "Stop", ""];
const OUTCOMES = ["ok", "ok", "ok", "block", "error", "timeout"];
const STAGES = ["parse", "rules", "history", "write"];
const TOOLS = ["Bash", "Read", "Edit", "REPL"];
const T0 = 1_760_000_000_000;

let seed = 42;

const rnd = () => {
  seed = (seed * 1664525 + 1013904223) % 4294967296;

  return seed / 4294967296;
};

const pick = (xs: readonly string[]): string => xs[Math.floor(rnd() * xs.length)] ?? "";
const num = (max: number) => Math.round(rnd() * max * 10) / 10;

const hookLine = (i: number): HookLine => {
  const boot = num(90);
  const stages: Record<string, number> = {};

  for (const s of STAGES) if (rnd() < 0.6) stages[s] = num(40);
  const staged = Object.values(stages).reduce((a, b) => a + b, 0);
  const ms = Math.round((boot + staged + num(rnd() < 0.1 ? 1500 : 30)) * 10) / 10;
  const line: HookLine = { kind: "hook", at: T0 + i * 1000, hook: pick(HOOKS), event: pick(EVENTS), ms, boot, stages, outcome: pick(OUTCOMES) };

  if (rnd() < 0.7) line.tool = pick(TOOLS);

  return line;
};

const meta = join(out, "meta");

rmSync(meta, { recursive: true, force: true });

mkdirSync(join(meta, "history"), { recursive: true });

mkdirSync(join(meta, "hook-timing"), { recursive: true });

for (const ws of WS) {
  const timing = Array.from({ length: 120 }, (_, i) => JSON.stringify(hookLine(i)));
  const history: string[] = [];

  for (let i = 0; i < 60; i++) {
    const id = `${ws}-${i}`;

    if (rnd() < 0.85) history.push(JSON.stringify({ kind: "claude", at: T0 + i * 2000, event: "PreToolUse", tool: "Bash", id }));
    history.push(JSON.stringify({ kind: "claude", at: T0 + i * 2000 + 500, event: pick(["PostToolUse", "PostToolUseFailure"]), tool: "Bash", id }));
    history.push(JSON.stringify({ kind: "stage", at: T0 + i * 2000 + 600, stage: "implement" }));
  }

  history.push("not json at all", JSON.stringify({ kind: "unknown", at: 1 }));
  writeFileSync(join(meta, "hook-timing", `${ws}.jsonl`), timing.join("\n") + "\n");
  writeFileSync(join(meta, "history", `${ws}.jsonl`), history.join("\n") + "\n");
}

const root = mkdtempSync(join(tmpdir(), "history-golden-"));

cpSync(meta, join(root, ".overbridge"), { recursive: true });

const cli = join(import.meta.dir, "..", "src", "cli.ts");

const cases: [string, string[]][] = [
  ["hooks.txt", ["--by", "hooks"]],
  ["hooks.json", ["--by", "hooks", "--json"]],
  ["hooks-alpha.txt", ["--by", "hooks", "--ws", "alpha"]],
];

for (const [name, args] of cases) {
  const proc = Bun.spawnSync({ cmd: [process.execPath, cli, "history", ...args], env: { ...process.env, OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: "" }, stdout: "pipe", stderr: "pipe" });

  if (proc.exitCode !== 0) throw new Error(`${name}: ${proc.stderr.toString()}`);
  writeFileSync(join(out, name), proc.stdout.toString());
}

rmSync(root, { recursive: true, force: true });
