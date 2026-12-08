import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CHAIN_ADVICE, CHAIN_AT, chainAdviceFor, chainStore, hookChainAdvice, type ChainDeps, type ChainState } from "../src/repl-chain-nudge";
import { TOOLS, toArgv } from "../src/native-tools";

function deps(): ChainDeps & { state: () => ChainState | undefined } {
  let s: ChainState | undefined;

  return { load: () => s, save: (n) => (s = n), now: () => 1_000, state: () => s };
}

const bashes = (d: ChainDeps, n: number) => Array.from({ length: n }, () => chainAdviceFor("PostToolUse", "Bash", d));

describe("chain advice", () => {
  test("only the 30th Bash call of a REPL call is advised", () => {
    const d = deps();

    chainAdviceFor("PreToolUse", "REPL", d);
    const out = bashes(d, CHAIN_AT + 5);

    expect(out.findIndex((x) => x !== undefined)).toBe(CHAIN_AT - 1);
    expect(out.filter((x) => x !== undefined)).toEqual([CHAIN_ADVICE]);
  });

  test("a new REPL call restarts the count, so it is advised again", () => {
    const d = deps();

    chainAdviceFor("PreToolUse", "REPL", d);
    bashes(d, CHAIN_AT);
    chainAdviceFor("PostToolUse", "REPL", d);
    chainAdviceFor("PreToolUse", "REPL", d);

    expect(bashes(d, CHAIN_AT).filter((x) => x !== undefined)).toHaveLength(1);
  });

  test("Bash calls outside a REPL call never count", () => {
    const d = deps();

    expect(bashes(d, CHAIN_AT * 2).every((x) => x === undefined)).toBe(true);
    chainAdviceFor("PreToolUse", "REPL", d);
    chainAdviceFor("PostToolUse", "REPL", d);

    expect(bashes(d, CHAIN_AT * 2).every((x) => x === undefined)).toBe(true);
  });

  test("other tools and events do not count", () => {
    const d = deps();

    chainAdviceFor("PreToolUse", "REPL", d);

    for (let i = 0; i < CHAIN_AT * 2; i++) {
      chainAdviceFor("PreToolUse", "Bash", d);
      chainAdviceFor("PostToolUse", "Read", d);
    }

    expect(d.state()?.count).toBe(0);
  });

  test("a chain idle for ten minutes is stale", () => {
    let now = 0;
    let s: ChainState | undefined;
    const d: ChainDeps = { load: () => s, save: (n) => (s = n), now: () => now };

    chainAdviceFor("PreToolUse", "REPL", d);
    now = 11 * 60_000;

    expect(bashes(d, CHAIN_AT * 2).every((x) => x === undefined)).toBe(true);
  });
});

describe("advice text", () => {
  test("names the bulk tools", () => {
    for (const t of ["item_brief", "pr_status", "gh_issues", "status"]) expect(CHAIN_ADVICE).toContain("mcp__overbridge__" + t);
  });

  test("the example call is accepted by the native tool", () => {
    const m = /Example: mcp__overbridge__(\w+) (\{.*?\})\./.exec(CHAIN_ADVICE);
    const spec = TOOLS.find((s) => s.tool === m?.[1]);

    expect(spec).toBeDefined();
    // SAFETY: the example is JSON written in this repo
    expect("argv" in toArgv(spec!, JSON.parse(m![2]!))).toBe(true);
  });
});

describe("store", () => {
  test("a bad file reads as none and an unwritable dir does not throw", () => {
    const dir = mkdtempSync(join(tmpdir(), "chain-"));

    try {
      writeFileSync(join(dir, "w.json"), "{nope");
      expect(chainStore(dir, "w").load()).toBeUndefined();
      writeFileSync(join(dir, "w.json"), JSON.stringify({ active: "yes" }));
      expect(chainStore(dir, "w").load()).toBeUndefined();
      expect(() => chainStore(join(dir, "w.json", "x"), "w").save({ active: true, count: 1, advised: false, at: 1 })).not.toThrow();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("hookChainAdvice persists across calls and the env var turns it off", () => {
    const dir = mkdtempSync(join(tmpdir(), "chain-"));

    try {
      hookChainAdvice("PreToolUse", "REPL", dir, "w");
      const out = Array.from({ length: CHAIN_AT }, () => hookChainAdvice("PostToolUse", "Bash", dir, "w")).filter(Boolean);

      expect(out).toEqual([CHAIN_ADVICE]);
      hookChainAdvice("PreToolUse", "REPL", dir, "w");

      const off = Array.from({ length: CHAIN_AT }, () => hookChainAdvice("PostToolUse", "Bash", dir, "w", { OVERBRIDGE_NO_REPL_CHAIN_NUDGE: "1" }));

      expect(off.every((x) => x === undefined)).toBe(true);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
