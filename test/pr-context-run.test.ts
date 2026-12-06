import { afterEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CONTEXT_VERSION, type PrContext } from "../src/pr-context";
import { contextDir, listStored, parseReply, readStored } from "../src/pr-context-run";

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

  test("listing names the repo's own PRs, skipping foreign, non-numeric and unreadable files", () => {
    const dir = meta();
    put(dir, "o-r-7.json", JSON.stringify(bundle("o/r", 7)));
    put(dir, "o-r-12.json", JSON.stringify(bundle("o/r", 12)));
    put(dir, "o-r-x.json", JSON.stringify(bundle("o/r", 1)));
    put(dir, "o-r-0.json", JSON.stringify(bundle("o/r", 0)));
    put(dir, "o-r-5.json", "{");
    put(dir, "p-q-3.json", JSON.stringify(bundle("p/q", 3)));

    expect(listStored(dir, "o/r").sort((a, b) => a - b)).toEqual([7, 12]);
  });

  test("listing a repo with no folder yet is empty", () => {
    expect(listStored(join(tmpdir(), "pr-context-no-such-meta"), "o/r")).toEqual([]);
  });
});

describe("parseReply", () => {
  test("accepts a served bundle and a failure with its reason", () => {
    expect(parseReply(JSON.stringify({ ok: true, bundle: bundle("o/r", 7), ageMs: 5 }))?.ok).toBe(true);
    expect(parseReply(JSON.stringify({ ok: false, reason: "paused", paused: true }))).toEqual({ ok: false, reason: "paused", paused: true });
  });

  test("rejects what is not a reply, so the caller falls back", () => {
    expect(parseReply("not json")).toBeUndefined();
    expect(parseReply(JSON.stringify({ ok: true }))).toBeUndefined();
    expect(parseReply(JSON.stringify({ ok: true, bundle: { pr: 7 } }))).toBeUndefined();
    expect(parseReply(JSON.stringify({ ok: false }))).toBeUndefined();
    expect(parseReply(JSON.stringify({ error: "x" }))).toBeUndefined();
  });
});
