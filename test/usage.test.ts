import { describe, expect, test } from "bun:test";
import type { JsonObject } from "../src/json";
import { cacheHitRate, parseUsage } from "../src/usage";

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
