import { describe, expect, test } from "bun:test";
import { conflictOf, contextKeyOf, CONTEXT_VERSION, isFresh, readBundle, UNPROBED_TTL_MS, type ContextReview, type ContextThread, type GitResult, type PrContext } from "../src/pr-context";

const SHA_A = "a".repeat(40);
const SHA_B = "b".repeat(40);

const threads: ContextThread[] = [{ id: "T1", path: "src/a.ts", line: 12, outdated: false, hunk: "@@ -1 +1 @@\n-a\n+b", author: "copilot", bot: true, comments: [{ id: "c-T1", author: "copilot", bot: true, body: "please rename", createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-02T00:00:00Z" }] }];

const reviews: ContextReview[] = [{ id: "R1", author: "dev", bot: false, state: "CHANGES_REQUESTED", body: "fix it", submittedAt: "2026-01-02T12:00:00Z" }];

describe("key", () => {
  test("moves with the head and with the newest comment or review", () => {
    const key = contextKeyOf(SHA_A, threads, reviews);
    expect(key).toBe(SHA_A + ":2026-01-02T12:00:00Z");
    expect(contextKeyOf(SHA_B, threads, reviews)).not.toBe(key);
  });
});

const git = (answers: Record<string, GitResult>) => (args: string[]): GitResult => answers[args[0]!] ?? { ok: false, stdout: "" };

describe("conflictOf", () => {
  test("clean merge with behind and ahead counts", () => {
    const g = git({ "cat-file": { ok: true, stdout: "" }, "rev-list": { ok: true, stdout: "3\t2\n" }, "merge-tree": { ok: true, stdout: "deadbeef\n" } });
    expect(conflictOf(g, SHA_B, SHA_A)).toEqual({ known: true, behind: 3, ahead: 2, conflicts: false, files: [] });
  });

  test("a conflicted merge names its files", () => {
    const g = git({ "cat-file": { ok: true, stdout: "" }, "rev-list": { ok: true, stdout: "1\t1\n" }, "merge-tree": { ok: false, stdout: "deadbeef\nsrc/a.ts\nsrc/b.ts\n" } });
    expect(conflictOf(g, SHA_B, SHA_A)).toEqual({ known: true, behind: 1, ahead: 1, conflicts: true, files: ["src/a.ts", "src/b.ts"] });
  });

  test("commits missing from the clone are unknown, not clean", () => {
    const g = git({ "cat-file": { ok: false, stdout: "" } });
    expect(conflictOf(g, SHA_B, SHA_A)).toMatchObject({ known: false });
  });

  test("a merge-tree failure with no files is unknown", () => {
    const g = git({ "cat-file": { ok: true, stdout: "" }, "rev-list": { ok: true, stdout: "0\t4\n" }, "merge-tree": { ok: false, stdout: "" } });
    expect(conflictOf(g, SHA_B, SHA_A)).toMatchObject({ known: false, behind: 0, ahead: 4 });
  });

  test("no commit ids is unknown", () => {
    expect(conflictOf(git({}), "", SHA_A)).toMatchObject({ known: false });
  });
});

const bundle = (over: Partial<PrContext> = {}): PrContext => ({
  v: CONTEXT_VERSION,
  slug: "o/r",
  pr: 7,
  title: "feat: x",
  state: "OPEN",
  url: "https://github.com/o/r/pull/7",
  headSha: SHA_A,
  baseRef: "main",
  baseSha: SHA_B,
  mergeable: "MERGEABLE",
  mergeStateStatus: "BLOCKED",
  checks: "FAILURE",
  updatedAt: "2026-01-03T00:00:00Z",
  builtAt: 1_000,
  key: "k",
  threads,
  reviews,
  requested: [{ login: "copilot-pull-request-reviewer", bot: true }],
  rows: [{ name: "build", bucket: "fail", link: "https://github.com/o/r/actions/runs/55/job/66" }],
  failing: [{ name: "build", state: "FAILURE", link: "l", logTail: "boom" }],
  conflict: { known: true, behind: 0, ahead: 1, conflicts: false, files: [] },
  truncated: [],
  ...over,
});

describe("isFresh", () => {
  const b = bundle();
  const now = b.builtAt + UNPROBED_TTL_MS + 1;
  const probe = { at: b.builtAt + 10, headSha: b.headSha, updatedAt: b.updatedAt, checks: b.checks, mergeStateStatus: b.mergeStateStatus, immutable: false };

  test("is served for the unprobed window whatever the store says", () => {
    expect(isFresh(b, { ...probe, headSha: SHA_B }, false, b.builtAt + 1_000)).toBe(true);
  });

  test("a write drops it at once", () => {
    expect(isFresh(b, probe, true, b.builtAt + 1)).toBe(false);
  });

  test("past the window it needs a store that looked since and still agrees", () => {
    expect(isFresh(b, probe, false, now)).toBe(true);
    expect(isFresh(b, { ...probe, headSha: SHA_B }, false, now)).toBe(false);
    expect(isFresh(b, { ...probe, updatedAt: "2026-02-01T00:00:00Z" }, false, now)).toBe(false);
    expect(isFresh(b, { ...probe, checks: "SUCCESS" }, false, now)).toBe(false);
    expect(isFresh(b, { ...probe, at: b.builtAt - 5 }, false, now)).toBe(false);
    expect(isFresh(b, undefined, false, now)).toBe(false);
  });

  test("a bundle built in the future is not served past the window", () => {
    const ahead = { ...b, builtAt: b.builtAt + 9 * 3600_000 };
    expect(isFresh(ahead, undefined, false, b.builtAt)).toBe(false);
  });

  test("a finished PR never expires", () => {
    const done = bundle({ state: "MERGED" });
    expect(isFresh(done, undefined, false, done.builtAt + 10 * 24 * 3600_000)).toBe(true);
    expect(isFresh(done, { ...probe, immutable: true }, false, done.builtAt + 10 * 24 * 3600_000)).toBe(true);
    expect(isFresh(done, undefined, true, done.builtAt + 10)).toBe(false);
  });
});

describe("render and storage", () => {
  const b = bundle();

  test("readBundle round-trips and refuses another version or a broken file", () => {
    expect(readBundle(JSON.stringify(b))).toEqual(b);
    expect(readBundle(JSON.stringify({ ...b, v: 99 }))).toBeUndefined();
    // a version-1 file has neither rows nor requested: it is rebuilt, never read
    expect(readBundle(JSON.stringify({ ...b, v: 1, rows: undefined, requested: undefined }))).toBeUndefined();
    expect(readBundle(JSON.stringify({ ...b, rows: undefined }))).toBeUndefined();
    expect(readBundle("{")).toBeUndefined();
  });
});
