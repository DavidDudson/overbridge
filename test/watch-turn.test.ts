import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { inWatchTurn, isWatchPrompt } from "../src/watch-turn";
import { promptFor, TriggerKind } from "../src/watch";

test("every task the watch types is a watch prompt", () => {
  for (const kind of Object.values(TriggerKind)) {
    expect(isWatchPrompt(promptFor([{ kind, key: "k", why: "w" }], "https://github.com/o/r/pull/1"))).toBe(true);
  }
});

test("a user prompt is not", () => {
  expect(isWatchPrompt("fix the bug")).toBe(false);
  expect(isWatchPrompt(undefined)).toBe(false);
});

test("the marker file is the watch turn", () => {
  const meta = mkdtempSync(join(tmpdir(), "wt-"));

  mkdirSync(join(meta, "agent"));
  writeFileSync(join(meta, "agent", "ws1.watch-turn"), "");
  expect(inWatchTurn(meta, "ws1")).toBe(true);
  expect(inWatchTurn(meta, "ws2")).toBe(false);
  rmSync(join(meta, "agent", "ws1.watch-turn"));
  expect(inWatchTurn(meta, "ws1")).toBe(false);
});
