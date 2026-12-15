import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { build, CORPUS_PATH, render } from "../tools/turn-corpus";

// crates/ob-turn replays this file (tests/corpus.rs): if turn-snapshot.ts, turn-diff-cache.ts, usage.ts or context-track.ts changes
// behaviour, the record changes here first, and the fixture is regenerated (just rust-turn-corpus) together with the Rust port.
describe("ob-turn corpus", () => {
  test("TypeScript still produces every recorded result", () => {
    const recorded = readFileSync(CORPUS_PATH, "utf8").split("\n");
    const now = render(build()).split("\n");

    expect(recorded.length).toBeGreaterThan(200);
    expect(now.filter((line, i) => line !== recorded[i]).slice(0, 2)).toEqual([]);
    expect(now.length).toBe(recorded.length);
  });
});
