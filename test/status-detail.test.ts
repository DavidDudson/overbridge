import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { seedState } from "./helpers/seed-state";
import { agentStatePath, markSubagent, readAgentDetail } from "../src/agent-state";
import { cacheIsStale, STALE_CACHE_MS } from "../src/sidebar";

let tmp: string;
let meta: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-detail-"));
  meta = join(tmp, ".overbridge");
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
});

describe("stale cache", () => {
  test("dims only past the threshold, never for a missing cache", () => {
    expect(cacheIsStale(1000, 1000 + STALE_CACHE_MS)).toBe(false);
    expect(cacheIsStale(1000, 1001 + STALE_CACHE_MS)).toBe(true);
    expect(cacheIsStale(0, 1e12)).toBe(false);
    expect(cacheIsStale(undefined, 1e12)).toBe(false);
  });
});

describe("hook record", () => {
  test("since survives rewrites of the same state and resets on a change", () => {
    seedState(meta, "w", { state: "busy", at: 5000, since: 1000 });
    expect(readAgentDetail("w", 6000)?.since).toBe(1000);
    seedState(meta, "w", { state: "waiting", at: 7000, since: 7000, tool: "Bash" });
    const d = readAgentDetail("w", 8000);
    expect(d).toMatchObject({ state: "waiting", since: 7000, tool: "Bash", agents: 0 });
  });
  test("tool shows only with waiting", () => {
    seedState(meta, "w", { state: "busy", at: 1000, since: 1000, tool: "Bash" });
    expect(readAgentDetail("w", 2000)?.tool).toBeUndefined();
  });
  test("an old record without since falls back to at", () => {
    mkdirSync(join(meta, "agent"), { recursive: true });
    writeFileSync(agentStatePath(meta, "w"), JSON.stringify({ state: "busy", at: 4000 }));
    expect(readAgentDetail("w", 5000)?.since).toBe(4000);
  });
  test("agents counts subagents and live background shells", () => {
    seedState(meta, "w", { state: "done", at: Date.now(), since: Date.now(), bg: [111, 222] });
    markSubagent(meta, "w", "a1");
    expect(readAgentDetail("w", Date.now(), (p) => p === 111)).toMatchObject({ state: "bg", agents: 2 });
  });
  test("a tool name with control characters is dropped by the reader", () => {
    mkdirSync(join(meta, "agent"), { recursive: true });
    writeFileSync(agentStatePath(meta, "w"), JSON.stringify({ state: "waiting", at: Date.now(), tool: "Ba\x1b]0;x\x07sh" }));
    expect(readAgentDetail("w")?.tool).toBeUndefined();
  });
});
