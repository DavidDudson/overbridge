import { describe, expect, test } from "bun:test";
import { contextByCheck, tokenText } from "../src/context-stats";
import type { HistoryRecord } from "../src/history";

describe("context views", () => {
  const records: HistoryRecord[] = [
    { kind: "claude", at: 10, event: "PreToolUse", tool: "Bash", id: "t1", label: "bun test", pattern: "bun test" },
    { kind: "claude", at: 20, event: "PostToolUse", tool: "Bash", id: "t1" },
    { kind: "check", at: 18, repo: "r", command: "bun test", cls: "test", queuedMs: 0, runMs: 5, exit: 0 },
    { kind: "context", at: 30, end: 2000, start: 1000, added: 1000, calls: [{ id: "t1", tool: "Bash", before: 1000, after: 1900, added: 800 }], loads: [{ kind: "nested", src: "~/a/CLAUDE.md", tokens: 100, call: "t1" }] },
  ];

  test("a check run takes the context of the Bash call that held it", () => {
    expect(contextByCheck("w", records).get(18)).toMatchObject({ id: "t1", added: 800 });
  });

  test("token text", () => {
    expect([850, 3400, 12_300, 1_250_000, undefined].map(tokenText)).toEqual(["850", "3.4k", "12k", "1.3M", "-"]);
  });
});
