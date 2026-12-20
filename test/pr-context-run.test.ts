import { afterEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CONTEXT_VERSION, type PrContext } from "../src/pr-context";
import { contextDir, readStored } from "../src/pr-context-run";

const bundle = (slug: string, pr: number): PrContext => ({
  v: CONTEXT_VERSION,
  slug,
  pr,
  title: "t",
  state: "OPEN",
  url: "u",
  headSha: "a".repeat(40),
  baseRef: "main",
  baseSha: "b".repeat(40),
  mergeable: "MERGEABLE",
  mergeStateStatus: "CLEAN",
  checks: "SUCCESS",
  updatedAt: "2026-01-01T00:00:00Z",
  threads: [],
  reviews: [],
  requested: [],
  rows: [],
  truncated: [],
  builtAt: 1,
  key: "k",
  failing: [],
  conflict: { known: false },
});

const dirs: string[] = [];

function meta(): string {
  const dir = mkdtempSync(join(tmpdir(), "pr-context-run-"));
  dirs.push(dir);
  mkdirSync(contextDir(dir), { recursive: true });

  return dir;
}

const put = (dir: string, file: string, text: string) => writeFileSync(join(contextDir(dir), file), text);

afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

describe("stored bundles", () => {
  test("a bundle reads back for its own repo and PR only", () => {
    const dir = meta();
    put(dir, "o-r-7.json", JSON.stringify(bundle("o/r", 7)));

    expect(readStored(dir, "o/r", 7)?.pr).toBe(7);
    expect(readStored(dir, "o/r", 8)).toBeUndefined();
  });

  test("a file holding another repo's or PR's bundle is not served", () => {
    const dir = meta();
    put(dir, "o-r-7.json", JSON.stringify(bundle("x/y", 7)));
    put(dir, "o-r-9.json", JSON.stringify(bundle("o/r", 8)));

    expect(readStored(dir, "o/r", 7)).toBeUndefined();
    expect(readStored(dir, "o/r", 9)).toBeUndefined();
  });

  test("a corrupt file reads as none", () => {
    const dir = meta();
    put(dir, "o-r-7.json", "{");

    expect(readStored(dir, "o/r", 7)).toBeUndefined();
  });
});
