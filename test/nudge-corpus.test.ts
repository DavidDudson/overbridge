import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { build, CORPUS_PATH, render } from "../tools/nudge-corpus";

// crates/ob-hook replays this file (src/corpus_tests.rs): if read-nudge.ts, repl-chain-nudge.ts, zero-comments-nudge.ts, comment-detect.ts or
// missing-path.ts changes behaviour, the record changes here first, and the fixture is regenerated (just rust-nudge-corpus) together with the Rust port.
describe("ob-hook nudge corpus", () => {
  test("TypeScript still produces every recorded result", () => {
    const recorded = readFileSync(CORPUS_PATH, "utf8").split("\n");
    const now = render(build()).split("\n");

    expect(recorded.length).toBeGreaterThan(800);
    expect(now.filter((line, i) => line !== recorded[i]).slice(0, 2)).toEqual([]);
    expect(now.length).toBe(recorded.length);
  });
});
