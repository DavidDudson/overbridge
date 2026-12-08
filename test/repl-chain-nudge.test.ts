import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, utimesSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CHAIN_ADVICE, CHAIN_AT, chainAdviceFor, hookChainAdvice, STALE_MS } from "../src/repl-chain-nudge";
import { TOOLS, toArgv } from "../src/native-tools";

let dir: string;

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "chain-"));
});

afterEach(() => rmSync(dir, { recursive: true, force: true }));

const ev = (event: string, tool?: string, now?: number) => chainAdviceFor(event, tool, dir, "w", now);
const bashes = (n: number, event = "PostToolUse") => Array.from({ length: n }, () => ev(event, "Bash"));
const adviceCount = (out: (string | undefined)[]) => out.filter((x) => x !== undefined).length;

describe("chain advice", () => {
  test("only the CHAIN_AT-th Bash call of a REPL call is advised", () => {
    ev("PreToolUse", "REPL");
    const out = bashes(CHAIN_AT + 5);

    expect(out.findIndex((x) => x !== undefined)).toBe(CHAIN_AT - 1);
    expect(out.filter((x) => x !== undefined)).toEqual([CHAIN_ADVICE]);
  });

  test("failed Bash calls count too", () => {
    ev("PreToolUse", "REPL");

    expect(adviceCount(bashes(CHAIN_AT, "PostToolUseFailure"))).toBe(1);
  });

  test("a new REPL call restarts the count, so it is advised again", () => {
    ev("PreToolUse", "REPL");
    bashes(CHAIN_AT);
    ev("PostToolUse", "REPL");
    ev("PreToolUse", "REPL");

    expect(adviceCount(bashes(CHAIN_AT))).toBe(1);
  });

  test("Bash calls outside a REPL call never count", () => {
    expect(adviceCount(bashes(CHAIN_AT * 2))).toBe(0);
    ev("PreToolUse", "REPL");
    ev("PostToolUse", "REPL");

    expect(adviceCount(bashes(CHAIN_AT * 2))).toBe(0);
  });

  test.each([
    ["PostToolUse", "REPL"],
    ["PostToolUseFailure", "REPL"],
    ["UserPromptSubmit", undefined],
    ["Stop", undefined],
  ])("%s ends the chain", (event, tool) => {
    ev("PreToolUse", "REPL");
    bashes(CHAIN_AT - 1);
    ev(event, tool);

    expect(adviceCount(bashes(CHAIN_AT * 2))).toBe(0);
  });

  test("other tools and events do not count", () => {
    ev("PreToolUse", "REPL");

    for (let i = 0; i < CHAIN_AT * 2; i++) {
      ev("PreToolUse", "Bash");
      ev("PostToolUse", "Read");
    }

    expect(adviceCount(bashes(CHAIN_AT - 1))).toBe(0);
  });

  test("a chain idle past the stale window is ignored", () => {
    ev("PreToolUse", "REPL");
    bashes(CHAIN_AT - 1);
    const old = new Date(Date.now() - STALE_MS - 60_000);

    utimesSync(join(dir, "w.chain"), old, old);

    expect(adviceCount(bashes(CHAIN_AT * 2))).toBe(0);
  });

  test("chains are per workspace", () => {
    ev("PreToolUse", "REPL");
    bashes(CHAIN_AT - 1);

    expect(chainAdviceFor("PostToolUse", "Bash", dir, "other")).toBeUndefined();
    expect(ev("PostToolUse", "Bash")).toBe(CHAIN_ADVICE);
  });
});

describe("advice text", () => {
  test("names the bulk tools", () => {
    for (const t of ["item_brief", "pr_status", "gh_issues", "status"]) expect(CHAIN_ADVICE).toContain("mcp__overbridge__" + t);
  });

  test("the example call is accepted by the native tool", () => {
    const m = /Example: mcp__overbridge__(\w+) (\{.*?\})\./.exec(CHAIN_ADVICE);
    const spec = TOOLS.find((s) => s.tool === m?.[1]);

    if (!m || !spec) throw new Error("CHAIN_ADVICE has no Example the native tool table knows");

    // SAFETY: the example is JSON written in this repo
    expect("argv" in toArgv(spec, JSON.parse(m[2] ?? "{}"))).toBe(true);
  });
});

describe("hook entry", () => {
  test("keeps state under the meta folder, and the env var turns it off", () => {
    hookChainAdvice("PreToolUse", "REPL", dir, "w");
    const out = Array.from({ length: CHAIN_AT }, () => hookChainAdvice("PostToolUse", "Bash", dir, "w"));

    expect(out.filter(Boolean)).toEqual([CHAIN_ADVICE]);
    hookChainAdvice("PreToolUse", "REPL", dir, "w");

    const off = Array.from({ length: CHAIN_AT }, () => hookChainAdvice("PostToolUse", "Bash", dir, "w", { OVERBRIDGE_NO_REPL_CHAIN_NUDGE: "1" }));

    expect(off.every((x) => x === undefined)).toBe(true);
  });

  test("an unwritable folder never throws", () => {
    expect(() => chainAdviceFor("PreToolUse", "REPL", join(dir, "w.chain", "x"), "w")).not.toThrow();
  });
});
