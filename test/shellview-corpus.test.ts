import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { type Case, record } from "../tools/shellview-corpus";

const corpus = readFileSync(new URL("../proto/fixtures/shellview/corpus.jsonl", import.meta.url), "utf8").split("\n").filter((l) => l !== "");

// crates/ob-shellview replays this file (tests/corpus.rs): if shell-view.ts or bash-pattern.ts changes behaviour, the record changes
// here first, and the fixture is regenerated (just rust-shellview-corpus) together with the Rust port.
describe("ob-shellview corpus", () => {
  test("TypeScript still produces every recorded result", () => {
    expect(corpus.length).toBeGreaterThan(1000);

    // SAFETY: every line of corpus.jsonl is a recorded Case plus its outputs, written by tools/shellview-corpus.ts
    const drift = corpus.filter((line) => JSON.stringify(record(JSON.parse(line) as Case)) !== line);

    expect(drift.slice(0, 3)).toEqual([]);
  });
});
