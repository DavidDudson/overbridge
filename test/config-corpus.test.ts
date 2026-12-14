import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { CORPUS_FILE, buildCorpus, corpusText } from "../tools/config-corpus";

const REGENERATE = "bun tools/config-corpus.ts";

test("every corpus case has its own name", () => {
  const names = buildCorpus().map((c) => `${c.kind}: ${c.name}`);

  expect(names.filter((n, i) => names.indexOf(n) !== i)).toEqual([]);
});

test("the Rust parity corpus matches what the TypeScript config code produces", () => {
  const onDisk = readFileSync(CORPUS_FILE, "utf8");
  const fresh = corpusText();
  const stale = buildCorpus().find((c, i) => JSON.stringify(c) !== JSON.stringify(JSON.parse(onDisk)[i]));

  expect(onDisk === fresh ? "fresh" : `stale at "${stale?.name ?? "the end"}": run ${REGENERATE}`).toBe("fresh");
});
