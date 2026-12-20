import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { focusedDiffArgs, pruneDiffCache, readCachedDiff, turnDiffDir, writeCachedDiff } from "../src/turn-diff-cache";
import { promptTitle, PROMPT_TITLE_CHARS, startTurn } from "../src/turn-snapshot";

describe("the turn diff cache", () => {
  test("a diff written for two trees reads back for them and for nothing else", () => {
    const meta = mkdtempSync(join(tmpdir(), "turncache-"));

    try {
      writeCachedDiff(meta, "a", "b", 3, "diff text\n");

      expect(readCachedDiff(meta, "a", "b", 3)).toBe("diff text\n");
      expect(readCachedDiff(meta, "a", "b", 5)).toBeUndefined();
      expect(readCachedDiff(meta, "b", "a", 3)).toBeUndefined();
    } finally {
      rmSync(meta, { recursive: true, force: true });
    }
  });

  test("old entries are pruned and new ones stay", () => {
    const meta = mkdtempSync(join(tmpdir(), "turncache-"));

    try {
      writeCachedDiff(meta, "a", "b", 3, "x");
      pruneDiffCache(meta, Date.now() + 1_000, 60_000);
      expect(readCachedDiff(meta, "a", "b", 3)).toBe("x");
      pruneDiffCache(meta, Date.now() + 120_000, 60_000);
      expect(readCachedDiff(meta, "a", "b", 3)).toBeUndefined();
      expect(turnDiffDir(meta)).toContain("turn-diff");
    } finally {
      rmSync(meta, { recursive: true, force: true });
    }
  });

  test("the viewer and the hook ask git for the same diff", () => {
    expect(focusedDiffArgs(3, "a", "b").slice(-4)).toEqual(["-U3", "a", "b", "--"]);
    expect(focusedDiffArgs(3, "a")).toContain("--no-ext-diff");
  });
});

describe("a turn's title", () => {
  test("the first non-empty line, squeezed and cut", () => {
    expect(promptTitle("\n  fix   the  bug \nmore")).toBe("fix the bug");
    expect(promptTitle("x".repeat(PROMPT_TITLE_CHARS + 50))).toHaveLength(PROMPT_TITLE_CHARS);
    expect(promptTitle("  \n ")).toBeUndefined();
    expect(promptTitle(undefined)).toBeUndefined();
  });

  test("a turn started with a prompt keeps it", () => {
    expect(startTurn([], 1, { r: "a".repeat(40) }, "do it")[0]).toMatchObject({ at: 1, prompt: "do it" });
    expect(startTurn([], 1, { r: "a".repeat(40) })[0]).not.toHaveProperty("prompt");
  });
});
