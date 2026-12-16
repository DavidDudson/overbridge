import { describe, expect, test } from "bun:test";
import type { PerfViews } from "../src/perf-cache";
import { perfDepsFile, refreshWithRust } from "../src/perf-rust";

const views: PerfViews = { at: 5, windows: {}, idle: [], idleDays: 7 };

function setup(rust: boolean) {
  const calls: string[] = [];

  const at = refreshWithRust({
    now: 9,
    ts: () => (calls.push("ts"), views),
    rust: (f) => (calls.push(`rust:${f}`), rust),
    file: "/meta/perf.json",
    write: () => calls.push("write"),
  });

  return { calls, at };
}

describe("refreshWithRust", () => {
  test("Rust writes the cache file and TypeScript is skipped", () => {
    const r = setup(true);
    expect(r.calls).toEqual(["rust:/meta/perf.json"]);
    expect(r.at).toBe(9);
  });

  test("TypeScript computes and writes the file when Rust cannot", () => {
    const r = setup(false);
    expect(r.calls).toEqual(["rust:/meta/perf.json", "ts", "write"]);
    expect(r.at).toBe(5);
  });
});

describe("perfDepsFile", () => {
  test("keeps links of workspaces that have them and the claims with a repo", () => {
    const store = { workspaces: () => ["a", "b"], read: () => [], append: () => undefined };
    // SAFETY: the object lists only the state fields `perfDepsFile` reads (`created`, `repos`, `iceboxed`, `removing`).
    const state = { version: 1, workspaces: { a: { created: "2025-01-01T00:00:00.000Z", repos: { r: {} } }, b: { repos: {}, created: "x" }, c: { repos: { r: {} }, iceboxed: true } } } as never;
    // SAFETY: the stub link carries the workspace name, the one field the assertion reads back.
    const file = perfDepsFile(store, { maxParallel: 2, usage: { series: () => ({ workspaces: new Map(), machine: [], limits: [] }), gapMs: 150_000 }, links: (ws) => (ws === "a" ? ({ ws } as never) : undefined) }, state, 7, Date.UTC(2025, 0, 1));
    expect(file).toMatchObject({ links: { a: { ws: "a" } }, maxParallel: 2, usageGapMs: 150_000, idleDays: 7, claims: [{ ws: "a", created: "2025-01-01T00:00:00.000Z", paused: false }, { ws: "c", paused: true }] });
    expect(Object.keys(file.links)).toEqual(["a"]);
  });
});
