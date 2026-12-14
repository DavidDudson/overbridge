import { afterAll, beforeAll, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

/** `history --by hooks|jobs` through the real CLI: they passed the usage check but printed the default summary. */

const CLI = join(import.meta.dir, "..", "src", "cli.ts");
let root: string;

beforeAll(() => {
  root = mkdtempSync(join(tmpdir(), "history-hooks-"));
  const meta = join(root, ".overbridge");
  mkdirSync(join(meta, "hook-timing"), { recursive: true });
  mkdirSync(join(meta, "history"), { recursive: true });
  writeFileSync(join(meta, "hook-timing", "w.jsonl"), JSON.stringify({ kind: "hook", at: 1, hook: "guard", event: "PreToolUse", ms: 120, boot: 80, stages: { rules: 10 }, outcome: "ok" }) + "\n");
  writeFileSync(join(meta, "history", "w.jsonl"), JSON.stringify({ kind: "claude", at: 1, event: "PostToolUse", id: "a" }) + "\n");
});

afterAll(() => rmSync(root, { recursive: true, force: true }));

const history = (...args: string[]) => {
  const p = Bun.spawnSync({ cmd: [process.execPath, CLI, "history", ...args], env: { ...process.env, OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: "" }, stdout: "pipe", stderr: "pipe" });

  return { code: p.exitCode, out: p.stdout.toString() };
};

test("--by hooks prints the hook latency table", () => {
  const r = history("--by", "hooks");

  expect(r.code).toBe(0);
  expect(r.out).toContain("guard       PreToolUse");
  expect(r.out).toContain("tool calls with no recorded PreToolUse: 1 of 1");
});

test("--by hooks --json carries rows, offenders and the missing count", () => {
  const out = JSON.parse(history("--by", "hooks", "--json").out);

  expect(out.rows).toEqual([{ hook: "guard", event: "PreToolUse", runs: 1, p50: 120, p95: 120, max: 120, bootP95: 80, blocked: 0, errors: 0, worstStage: "boot", impl: "ts" }]);
  expect(out.missingPre).toEqual({ calls: 1, missing: 1 });
});
