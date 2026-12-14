import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { CORPUS_FILE, corpusText } from "../tools/config-corpus";

test("the Rust parity corpus matches what the TypeScript config code produces", () => {
  expect(readFileSync(CORPUS_FILE, "utf8")).toBe(corpusText());
});
