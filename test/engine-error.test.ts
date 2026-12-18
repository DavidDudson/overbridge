import { describe, expect, test } from "bun:test";
import { createReporter, ERROR_WINDOW_MS, ENGINE_KEY, isUnreachable, markReported } from "../src/engine-error";
import type { EngineErrorRecord, HistoryRecord, HistoryStore } from "../src/history";

function setup() {
  const records: HistoryRecord[] = [];
  const lines: string[] = [];
  let now = 1_000_000;
  const store: HistoryStore = { append: (ws, r) => void (ws === ENGINE_KEY && records.push(r)), read: () => records, workspaces: () => [ENGINE_KEY] };
  const reporter = createReporter({ store, now: () => now, build: () => "v1", log: (c, m) => void lines.push(`${c}: ${m}`) });

  // SAFETY: the store above appends only the reporter's records, which are all `engine-error` records
  return { records: records as EngineErrorRecord[], lines, reporter, advance: (ms: number) => (now += ms) };
}

describe("reportError", () => {
  test("logs and records the first occurrence at once", () => {
    const s = setup();
    s.reporter.report("server.reclaim", new Error("boom 1"), { ws: "w1", op: { cmd: "overbridge", argv: "overbridge reclaim apply", exit: 1, ms: 5 } });
    expect(s.records).toHaveLength(1);
    expect(s.records[0]).toMatchObject({ kind: "engine-error", component: "server.reclaim", count: 1, ws: "w1", build: "v1", op: { exit: 1 } });
  });

  test("a loop of one failure writes one record a window with the count", () => {
    const s = setup();

    for (let i = 0; i < 50; i++) {
      s.advance(100);
      s.reporter.report("server", new Error(`boom ${i}`));
    }

    expect(s.lines).toHaveLength(1);
    expect(s.records).toHaveLength(1);
    s.advance(ERROR_WINDOW_MS);
    s.reporter.report("server", new Error("boom 99"));
    expect(s.records).toHaveLength(2);
    expect(s.lines[1]).toContain("x50 since the last line");
    expect(s.records[1]?.count).toBe(50);
  });

  test("flush writes counts still held", () => {
    const s = setup();
    s.reporter.report("a", new Error("x"));
    s.reporter.report("a", new Error("x"));
    s.reporter.flush();
    expect(s.records.map((r) => r.count)).toEqual([1, 1]);
  });

  test("different causes are different records; fatal writes at once", () => {
    const s = setup();
    s.reporter.report("a", new Error("x"));
    s.reporter.report("a", new Error("y"));
    s.reporter.report("a", new Error("x"), { fatal: true });
    expect(s.records).toHaveLength(3);
  });

});

describe("reportError repeats and dedupe", () => {
  test("repeats held back when a burst stops are written by the trailing timer", () => {
    const records: HistoryRecord[] = [];
    const timers: (() => void)[] = [];
    const store: HistoryStore = { append: (ws, r) => void (ws === ENGINE_KEY && records.push(r)), read: () => records, workspaces: () => [ENGINE_KEY] };
    const r = createReporter({ store, now: () => 1_000_000, build: () => "v", log: () => {}, later: (fn) => void timers.push(fn) });

    for (let i = 0; i < 5; i++) r.report("server", new Error("same"));
    expect(records).toHaveLength(1);
    expect(timers).toHaveLength(1);
    timers[0]!();
    expect(records.map((x) => x.kind === "engine-error" && x.count)).toEqual([1, 4]);
  });

  test("an error reported once is not recorded again when a caller rethrows it", () => {
    const s = setup();
    const err = new Error("refresh of ws1 timed out");
    s.reporter.report("server.worker", err);
    s.reporter.report("server.cache", err, { what: "top" });
    expect(s.records).toHaveLength(1);
    expect(s.lines).toHaveLength(1);
  });

  test("a wrapped error marked as reported is not recorded", () => {
    const s = setup();
    s.reporter.report("sweep", markReported(new Error("refresh of ws1 timed out")));
    expect(s.records).toHaveLength(0);
  });

  test("an unreachable network is logged but not recorded as an engine error", () => {
    const s = setup();
    s.reporter.report("server.cache", new Error("gh api graphql failed: error connecting to api.github.com"));
    s.reporter.report("server.pr-batch", new Error('Post "https://api.github.com/graphql": dial tcp 1.2.3.4:443: connect: network is unreachable'));
    expect(s.lines).toHaveLength(2);
    expect(s.records).toHaveLength(0);
  });

  test("a fatal unreachable error is still recorded", () => {
    const s = setup();
    s.reporter.report("server", new Error("error connecting to api.github.com"), { fatal: true });
    expect(s.records).toHaveLength(1);
  });

  test("a fatal report of an error first reported as nonfatal is still recorded", () => {
    const s = setup();
    const err = new Error("error connecting to api.github.com");
    s.reporter.report("server", err);
    expect(s.records).toHaveLength(0);
    s.reporter.report("crash", err, { fatal: true });
    s.reporter.report("server", err);
    expect(s.records.length).toBeGreaterThan(0);
  });

  test("isUnreachable keeps real failures", () => {
    expect(isUnreachable("dial tcp 1.2.3.4:443: i/o timeout")).toBe(true);
    expect(isUnreachable('Post "https://api.github.com/graphql": dial tcp 4.237.22.34:443: connect: connection refused')).toBe(true);
    expect(isUnreachable("connect ECONNREFUSED /tmp/meta/server.sock")).toBe(false);
    expect(isUnreachable("gh api graphql timed out after 30s")).toBe(false);
    expect(isUnreachable("GitHub reply was not JSON: gh: HTTP 502")).toBe(false);
  });

  test("never throws", () => {
    const store: HistoryStore = { append: () => { throw new Error("disk"); }, read: () => [], workspaces: () => [] };
    const r = createReporter({ store, now: Date.now, build: () => "v", log: () => { throw new Error("log"); } });
    expect(() => r.report("a", new Error("x"))).not.toThrow();
  });
});
