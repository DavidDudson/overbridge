import { describe, expect, test } from "bun:test";
import type { PerfViews } from "../src/perf-cache";
import { firstDiff, perfDepsFile, perfRustMode, refreshWithRust } from "../src/perf-rust";

const views: PerfViews = { at: 5, windows: {}, idle: [], idleDays: 7 };

function setup(mode: "off" | "shadow" | "on", rust: (file: string) => boolean, shadowText: string | Error = JSON.stringify(views)) {
  const calls: string[] = [];
  const logs: object[] = [];
  let ticks = 0;

  const at = refreshWithRust({
    mode,
    now: 9,
    ts: () => (calls.push("ts"), views),
    rust: (f) => (calls.push(`rust:${f}`), rust(f)),
    file: "/meta/perf.json",
    shadowFile: "/meta/perf.json.shadow",
    write: () => calls.push("write"),
    readText: () => {
      if (shadowText instanceof Error) throw shadowText;

      return shadowText;
    },
    remove: (f) => calls.push(`remove:${f}`),
    log: (l) => logs.push(l),
    clock: () => (ticks += 10),
  });

  return { calls, logs, at };
}

describe("refreshWithRust", () => {
  test("off asks no one but TypeScript", () => {
    const r = setup("off", () => true);
    expect(r.calls).toEqual(["ts", "write"]);
    expect(r.at).toBe(5);
  });

  test("on lets Rust write the cache file and skips TypeScript", () => {
    const r = setup("on", () => true);
    expect(r.calls).toEqual(["rust:/meta/perf.json"]);
    expect(r.at).toBe(9);
  });

  test("on falls back to TypeScript when Rust cannot", () => {
    const r = setup("on", () => false);
    expect(r.calls).toEqual(["rust:/meta/perf.json", "ts", "write"]);
    expect(r.logs).toEqual([{ at: 9, ok: false, fallback: true }]);
    expect(r.at).toBe(5);
  });

  test("shadow keeps TypeScript's file and logs equal bytes with both timings", () => {
    const r = setup("shadow", () => true);
    expect(r.calls).toEqual(["ts", "write", "rust:/meta/perf.json.shadow", "remove:/meta/perf.json.shadow"]);
    expect(r.logs).toEqual([{ at: 9, ok: true, equal: true, tsMs: 10, rustMs: 10 }]);
  });

  test("shadow logs the first differing path and no value", () => {
    const other = JSON.stringify({ ...views, idleDays: 8 });
    const r = setup("shadow", () => true, other);
    expect(r.logs).toEqual([{ at: 9, ok: true, equal: false, tsMs: 10, rustMs: 10, diff: "$.idleDays" }]);
  });

  test("shadow whose file cannot be read is logged, cleaned up and does not fail the refresh", () => {
    const r = setup("shadow", () => true, new Error("ENOENT"));
    expect(r.logs).toEqual([{ at: 9, ok: false, tsMs: 10, rustMs: 10, unreadable: true }]);
    expect(r.calls.at(-1)).toBe("remove:/meta/perf.json.shadow");
    expect(r.at).toBe(5);
  });

  test("shadow logs a Rust run that failed", () => {
    expect(setup("shadow", () => false).logs).toEqual([{ at: 9, ok: false, tsMs: 10, rustMs: 10 }]);
  });
});

describe("perfRustMode", () => {
  test.each([
    ["on", {}, "on"],
    ["on", { OVERBRIDGE_NO_RUST: "1" }, "off"],
    ["shadow", { OVERBRIDGE_NO_RUST: "0" }, "shadow"],
  ] as const)("%s with %o is %s", (mode, env, want) => {
    expect(perfRustMode(mode, env)).toBe(want);
  });
});

describe("firstDiff", () => {
  test.each([
    [{ a: [1, { b: 2 }] }, { a: [1, { b: 3 }] }, "$.a[1].b"],
    [{ a: 1 }, { a: 1, b: 2 }, "$.b"],
    [[1, 2], [1], "$[1]"],
    [{ a: 1, b: 2 }, { b: 2, a: 1 }, "$ (key order)"],
    [{ a: 1 }, { a: 1 }, undefined],
  ])("%j vs %j", (a, b, want) => {
    expect(firstDiff(a, b)).toBe(want);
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
