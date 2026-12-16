import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { PROBE_QUERY } from "../src/prlist-probe";
import { loadScript, queryCost, replayDay } from "../tools/bench-prlist-points";

// the TypeScript half of crates/obd/tests/prlist_points.rs: both pin their own side of `expected` in the shared day script
const FIXTURES = join(import.meta.dir, "..", "crates", "ob-gh", "tests", "fixtures");
const recorded = JSON.parse(readFileSync(join(FIXTURES, "prlist-read.json"), "utf8"));

describe("prlist points", () => {
  test("the cost model prices the recorded queries", () => {
    expect(queryCost(PROBE_QUERY)).toBe(1);
    expect([1, 4, 10, 25].map((n) => queryCost(recorded.text.detailQuery, n))).toEqual([1, 4, 11, 27]);
    expect(recorded.text.reviewQueries.map((q: { expected: string }) => queryCost(q.expected))).toEqual([1, 13, 53]);
  });

  test("a simulated day costs the TS path its pinned points, and the Rust path no more", async () => {
    // SAFETY: loadScript parses the pinned script file, which always carries the expected block.
    const script = loadScript() as ReturnType<typeof loadScript> & { expected: { rust: { points: number }; ts: { points: number; calls: Record<string, number> } } };
    const day = await replayDay(script);

    expect({ points: day.points, calls: day.calls }).toEqual(script.expected.ts);
    expect(script.expected.rust.points).toBeLessThanOrEqual(script.expected.ts.points);
    // replays 2880 ticks of the refresh: 0.7 s alone, over bun's 5 s default on a loaded CI shard
  }, 30_000);
});
