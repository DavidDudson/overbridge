import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CLEANUP_FACT_TTL_MS, cachedExec, IMMUTABLE_MAX_AGE_MS, loadFacts, type PrFactEntry, saveFacts } from "../src/cleanup-gather";
import { FETCH_REUSE_MS, fetchOnce } from "../src/git";
import type { RunResult } from "../src/util";

const ok = (stdout: string): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });

describe("fetchOnce", () => {
  test("a start fetches a repo once, and again after the reuse window", () => {
    let fetches = 0;
    let t = 1000;
    const spec = { name: "fetch-once-repo", url: "x" };
    const doFetch = () => void fetches++;
    fetchOnce(spec, () => t, doFetch);
    fetchOnce(spec, () => t + 5, doFetch);
    fetchOnce(spec, () => t + FETCH_REUSE_MS - 1, doFetch);
    expect(fetches).toBe(1);
    t += FETCH_REUSE_MS;
    fetchOnce(spec, () => t, doFetch);
    expect(fetches).toBe(2);
  });

  test("each repo has its own window", () => {
    let fetches = 0;
    const doFetch = () => void fetches++;
    fetchOnce({ name: "fetch-once-a", url: "x" }, () => 0, doFetch);
    fetchOnce({ name: "fetch-once-b", url: "x" }, () => 0, doFetch);
    expect(fetches).toBe(2);
  });
});

describe("cleanup fact cache", () => {
  let tmp: string;
  beforeEach(() => void (tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-facts-")))));
  afterEach(() => rmSync(tmp, { recursive: true, force: true }));

  const pull = ["gh", "api", "repos/{owner}/{repo}/pulls/7"];

  test("a merged PR is read once, however old the entry", () => {
    let calls = 0;
    let t = 0;
    const exec = cachedExec(() => (calls++, ok('{"merged_at":"2026-01-01T00:00:00Z"}')), () => t, new Map());
    exec(pull, "/a");
    t = 10 * CLEANUP_FACT_TTL_MS;
    exec(pull, "/a");
    expect(calls).toBe(1);
  });

  test("an open PR is read again once the TTL passes", () => {
    let calls = 0;
    let t = 0;
    const exec = cachedExec(() => (calls++, ok('{"merged_at":null}')), () => t, new Map(), CLEANUP_FACT_TTL_MS);
    exec(pull, "/a");
    t = CLEANUP_FACT_TTL_MS;
    exec(pull, "/a");
    expect(calls).toBe(2);
  });

  test("a merged read of a commit's PRs never expires", () => {
    let calls = 0;
    let t = 0;
    const exec = cachedExec(() => (calls++, ok('[{"merged_at":"2026-01-01T00:00:00Z"}]')), () => t, new Map());
    const cmd = ["gh", "api", "repos/{owner}/{repo}/commits/" + "a".repeat(40) + "/pulls"];
    exec(cmd, "/a");
    t = 10 * CLEANUP_FACT_TTL_MS;
    exec(cmd, "/a");
    expect(calls).toBe(1);
  });

  test.each([
    ["a list mixing an open and a merged PR still counts as merged for the commit read", '[{"merged_at":null},{"merged_at":"x"}]', 1],
    ["an empty list is read again", "[]", 2],
    ["unparseable output is read again", "oops", 2],
  ])("commit PR read: %s", (_name, stdout, calls) => {
    let n = 0;
    const exec = cachedExec(() => (n++, ok(stdout)), () => 0, new Map(), 0);
    const cmd = ["gh", "api", "repos/{owner}/{repo}/commits/" + "b".repeat(40) + "/pulls"];
    exec(cmd, "/a");
    exec(cmd, "/a");
    expect(n).toBe(calls);
  });

  test("a read that is not of one PR is never immutable", () => {
    let n = 0;
    const exec = cachedExec(() => (n++, ok('{"merged_at":"x"}')), () => 0, new Map(), 0);
    const cmd = ["gh", "api", "repos/{owner}/{repo}/pulls/7/files"];
    exec(cmd, "/a");
    exec(cmd, "/a");
    expect(n).toBe(2);
  });

  test("an immutable fact is dropped from the saved file after IMMUTABLE_MAX_AGE_MS", () => {
    const file = join(tmp, "old.json");
    saveFacts(new Map([["m", { at: 0, stdout: "{}", immutable: true }]]), IMMUTABLE_MAX_AGE_MS + 1, file);
    expect(loadFacts(file).size).toBe(0);
  });

  test("saved facts survive a new process; expired open ones and a damaged file do not", () => {
    const file = join(tmp, "facts.json");

    const store = new Map<string, PrFactEntry>([
      ["fresh", { at: 1000, stdout: "{}" }],
      ["old", { at: 0, stdout: "{}" }],
      ["merged", { at: 0, stdout: "{}", immutable: true }],
    ]);

    saveFacts(store, CLEANUP_FACT_TTL_MS + 1, file);
    const back = loadFacts(file);
    expect([...back.keys()].sort()).toEqual(["fresh", "merged"]);
    expect(back.get("merged")?.immutable).toBe(true);
    expect(loadFacts(join(tmp, "missing.json")).size).toBe(0);
    writeFileSync(file, "not json");
    expect(loadFacts(file).size).toBe(0);
  });
});
