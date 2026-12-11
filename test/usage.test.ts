import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { appendFileSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { recordHistory } from "../src/agent-hook";
import { fileStore } from "../src/history";
import type { JsonObject } from "../src/json";
import { cacheHitRate, parseUsage, takeUsage } from "../src/usage";

let dir: string;

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "overbridge-usage-"));
});

afterEach(() => rmSync(dir, { recursive: true, force: true }));

const line = (id: string, usage: JsonObject, extra: JsonObject = {}, model = "claude-x") =>
  JSON.stringify({ type: "assistant", sessionId: "s1", message: { id, model, usage }, ...extra }) + "\n";

const u = (input: number, output: number, create: number, read: number, more: JsonObject = {}) => ({ input_tokens: input, output_tokens: output, cache_creation_input_tokens: create, cache_read_input_tokens: read, ...more });

describe("parseUsage", () => {
  test("sums calls, counts a streamed message once and keeps its last line", () => {
    const t = parseUsage(line("a", u(2, 5, 100, 0)) + line("a", u(2, 50, 100, 0, { output_tokens_details: { thinking_tokens: 7 }, cache_creation: { ephemeral_1h_input_tokens: 100 } })) + line("b", u(3, 10, 0, 100)));

    expect(t).toMatchObject({ input: 5, output: 60, cacheCreate: 100, cacheCreate1h: 100, cacheRead: 100, thinking: 7, calls: 2, models: { "claude-x": 2 }, session: "s1" });
  });

  test("context is input plus cache of a call: last and peak", () => {
    const t = parseUsage(line("a", u(1, 1, 500, 0)) + line("b", u(1, 1, 0, 800)) + line("c", u(1, 1, 0, 300)));

    expect(t?.peakContext).toBe(801);
    expect(t?.lastContext).toBe(301);
  });

  test("subagent calls count for tokens but not for the main context", () => {
    const t = parseUsage(line("a", u(1, 1, 0, 100)) + line("b", u(9, 9, 0, 9000), { isSidechain: true }));

    expect(t).toMatchObject({ input: 10, calls: 2, sidechainCalls: 1, lastContext: 101, peakContext: 101 });
  });

  test("skips synthetic messages, other line types, bad lines and a transcript with no usage", () => {
    expect(parseUsage(line("a", u(0, 0, 0, 0), {}, "<synthetic>") + '{"type":"user","usage":1}\nnot json "usage"\n')).toBeUndefined();
    expect(parseUsage("")).toBeUndefined();
  });
});

test("cacheHitRate is the cached share of input, undefined with no input", () => {
  expect(cacheHitRate({ input: 100, cacheCreate: 100, cacheRead: 800 })).toBe(0.8);
  expect(cacheHitRate({ input: 0, cacheCreate: 0, cacheRead: 0 })).toBeUndefined();
});

describe("takeUsage on a transcript it has not seen", () => {
  const filler = (n: number) => line("old", u(1, 1, 0, 0)).repeat(n);

  test("a large one is earlier history: skipped, then only what it gains is counted", () => {
    const file = join(dir, "big.jsonl");
    writeFileSync(file, filler(3000));
    expect(takeUsage(dir, "ws", file)).toBeUndefined();
    appendFileSync(file, line("new", u(7, 1, 0, 0)));
    expect(takeUsage(dir, "ws", file)).toMatchObject({ calls: 1, input: 7 });
  });

  test("one read keeps to the newest bytes and never counts a cut line", () => {
    const file = join(dir, "grown.jsonl");
    writeFileSync(file, line("a", u(1, 1, 0, 0)));
    takeUsage(dir, "ws", file);
    appendFileSync(file, filler(80_000) + line("last", u(9, 9, 0, 0)));
    const t = takeUsage(dir, "ws", file);
    expect(t?.models["claude-x"]).toBeLessThan(80_000);
    expect(t?.input).toBeGreaterThanOrEqual(9);
  });
});

describe("takeUsage", () => {
  test("reads only what the transcript gained since the last call, whole lines only", () => {
    const file = join(dir, "t.jsonl");
    writeFileSync(file, line("a", u(1, 1, 0, 0)));
    expect(takeUsage(dir, "ws", file)?.calls).toBe(1);
    expect(takeUsage(dir, "ws", file)).toBeUndefined();
    appendFileSync(file, line("b", u(1, 1, 0, 0)) + '{"partial');
    expect(takeUsage(dir, "ws", file)?.calls).toBe(1);
    appendFileSync(file, '"}\n');
    expect(takeUsage(dir, "ws", file)).toBeUndefined();
  });

  test("another transcript, or a rewritten shorter one, is read from the start", () => {
    const a = join(dir, "a.jsonl");
    const b = join(dir, "b.jsonl");
    writeFileSync(a, line("a", u(1, 1, 0, 0)) + line("b", u(1, 1, 0, 0)));
    takeUsage(dir, "ws", a);
    writeFileSync(b, line("c", u(1, 1, 0, 0)));
    expect(takeUsage(dir, "ws", b)?.calls).toBe(1);
    writeFileSync(b, line("d", u(2, 2, 0, 0), {}, "m"));
    expect(takeUsage(dir, "ws", b)?.calls).toBe(1);
  });
});

test("a Stop hook records a usage record after the Stop, and a failing read costs nothing", () => {
  const file = join(dir, "t.jsonl");
  writeFileSync(file, line("a", u(4, 6, 10, 20)));
  const store = fileStore(join(dir, "h"));
  recordHistory("w", { hook_event_name: "Stop", session_id: "s1", transcript_path: file }, store, 1000, dir);
  const recs = store.read("w");

  expect(recs.map((r) => r.kind)).toEqual(["claude", "usage", "context"]);
  expect(recs[0]).toMatchObject({ event: "Stop", session: "s1" });
  expect(recs[1]).toMatchObject({ kind: "usage", at: 1000, input: 4, output: 6 });
  expect(recs[2]).toMatchObject({ kind: "context", at: 1000, end: 40, calls: [], loads: [] });

  // the next turn starts where this one ended, and grows from there
  appendFileSync(file, line("b", u(4, 10, 10, 96)));
  recordHistory("w", { hook_event_name: "Stop", session_id: "s1", transcript_path: file }, store, 1500, dir);
  expect(store.read("w").at(-1)).toMatchObject({ kind: "context", at: 1500, start: 40, end: 120, added: 80 });
  expect(() => recordHistory("w", { hook_event_name: "Stop", transcript_path: join(dir, "missing") }, store, 2000, dir)).not.toThrow();
});
