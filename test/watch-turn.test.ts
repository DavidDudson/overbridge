import { expect, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { inWatchTurn, isWatchPrompt, recordWatchTurn } from "../src/watch-turn";
import { watchTakesFacts } from "../src/watch-scope";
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

test("the marker follows the latest prompt", () => {
  const meta = mkdtempSync(join(tmpdir(), "wt-"));

  recordWatchTurn(meta, "ws1", "/resolve-feedback u (overbridge watch: review)");
  expect(inWatchTurn(meta, "ws1")).toBe(true);
  expect(inWatchTurn(meta, "ws2")).toBe(false);
  recordWatchTurn(meta, "ws1", "thanks, now do X");
  expect(inWatchTurn(meta, "ws1")).toBe(false);
  recordWatchTurn(meta, "ws1", undefined);
  expect(inWatchTurn(meta, "ws1")).toBe(false);
});

test("the watch takes one claimed, unstacked, covered PR of yours, and nothing else", () => {
  const base = { claims: 1, covered: true, stacked: false, own: true };

  expect(watchTakesFacts(base)).toBe(true);
  expect(watchTakesFacts({ ...base, claims: 2 })).toBe(false);
  expect(watchTakesFacts({ ...base, claims: 0 })).toBe(false);
  expect(watchTakesFacts({ ...base, covered: false })).toBe(false);
  expect(watchTakesFacts({ ...base, stacked: true })).toBe(false);
  expect(watchTakesFacts({ ...base, own: false })).toBe(false);
});
