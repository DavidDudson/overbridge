import { describe, expect, test } from "bun:test";
import type { JsonObject } from "../src/json";
import { conflictOf, contextKeyOf, CONTEXT_VERSION, isFresh, parseContext, readBundle, renderContext, UNPROBED_TTL_MS, viewOf, type GitResult, type PrContext } from "../src/pr-context";

const SHA_A = "a".repeat(40);
const SHA_B = "b".repeat(40);

const thread = (id: string, over: JsonObject = {}) => ({
  id,
  isResolved: false,
  isOutdated: false,
  path: "src/a.ts",
  line: 12,
  originalLine: 10,
  comments: {
    pageInfo: { hasNextPage: false },
    nodes: [{ id: "c-" + id, body: "please rename", createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-02T00:00:00Z", diffHunk: "@@ -1 +1 @@\n-a\n+b", author: { __typename: "Bot", login: "copilot" } }],
  },
  ...over,
});

const reply = (pull: JsonObject = {}) =>
  JSON.stringify({
    data: {
      repository: {
        pullRequest: {
          title: "feat: x",
          state: "OPEN",
          url: "https://github.com/o/r/pull/7",
          headRefOid: SHA_A,
          baseRefName: "main",
          baseRefOid: SHA_B,
          mergeable: "MERGEABLE",
          mergeStateStatus: "BLOCKED",
          updatedAt: "2026-01-03T00:00:00Z",
          reviewThreads: { pageInfo: { hasNextPage: false }, nodes: [thread("T1"), thread("T2", { isResolved: true }), thread("T3", { isOutdated: true, line: null })] },
          reviews: { pageInfo: { hasPreviousPage: false }, nodes: [{ id: "R1", state: "CHANGES_REQUESTED", body: "fix it", submittedAt: "2026-01-02T12:00:00Z", author: { __typename: "User", login: "dev" } }] },
          reviewRequests: { pageInfo: { hasNextPage: false }, nodes: [{ requestedReviewer: { __typename: "Bot", login: "copilot-pull-request-reviewer" } }, { requestedReviewer: { __typename: "Team", name: "core" } }, { requestedReviewer: null }] },
          commits: {
            nodes: [
              {
                commit: {
                  statusCheckRollup: {
                    contexts: {
                      pageInfo: { hasNextPage: false },
                      nodes: [
                        { __typename: "CheckRun", name: "build", status: "COMPLETED", conclusion: "FAILURE", detailsUrl: "https://github.com/o/r/actions/runs/55/job/66", startedAt: "2026-01-03T00:00:00Z" },
                        { __typename: "CheckRun", name: "lint", status: "COMPLETED", conclusion: "SUCCESS", detailsUrl: "https://github.com/o/r/actions/runs/55/job/67", startedAt: "2026-01-03T00:00:00Z" },
                      ],
                    },
                  },
                },
              },
            ],
          },
          ...pull,
        },
      },
      rateLimit: { cost: 1, remaining: 4000, resetAt: "2026-01-03T01:00:00Z" },
    },
  });

describe("parseContext", () => {
  const parsed = parseContext(reply(), "o/r", 7);
  const v = parsed.value;

  test("keeps unresolved threads with ids, bot flag, hunk, path and line", () => {
    expect(v.threads.map((t) => t.id)).toEqual(["T1", "T3"]);
    expect(v.threads[0]).toMatchObject({ path: "src/a.ts", line: 12, bot: true, author: "copilot", outdated: false });
    expect(v.threads[0]!.hunk).toContain("+b");
    expect(v.threads[0]!.comments[0]!.body).toBe("please rename");
  });

  test("an outdated thread with no line falls back to its original line", () => {
    expect(v.threads[1]).toMatchObject({ outdated: true, line: 10 });
  });

  test("reads reviews, head, base and the rolled-up checks", () => {
    expect(v.reviews).toEqual([{ id: "R1", author: "dev", bot: false, state: "CHANGES_REQUESTED", body: "fix it", submittedAt: "2026-01-02T12:00:00Z" }]);
    expect(v).toMatchObject({ v: CONTEXT_VERSION, headSha: SHA_A, baseSha: SHA_B, baseRef: "main", mergeStateStatus: "BLOCKED", checks: "FAILURE", updatedAt: "2026-01-03T00:00:00Z" });
    expect(v.rows.map((r) => [r.name, r.bucket])).toEqual([["build", "fail"], ["lint", "pass"]]);
  });

  test("reads the reviews still requested, bots flagged, teams by name", () => {
    expect(v.requested).toEqual([{ login: "copilot-pull-request-reviewer", bot: true }, { login: "core", bot: false }]);
  });

  test("reports the rate limit figures", () => {
    expect(parsed).toMatchObject({ cost: 1, remaining: 4000, resetAt: "2026-01-03T01:00:00Z" });
  });

  test("says what GitHub cut short", () => {
    const cut = parseContext(reply({ reviewThreads: { pageInfo: { hasNextPage: true }, nodes: [thread("T1", { comments: { pageInfo: { hasNextPage: true }, nodes: [] } })] } }), "o/r", 7).value;
    expect(cut.truncated.sort()).toEqual(["comments", "threads"]);
  });

  test("a PR GitHub does not have is an error, never an empty bundle", () => {
    expect(() => parseContext(JSON.stringify({ data: { repository: { pullRequest: null } }, errors: [{ message: "Could not resolve to a PullRequest" }] }), "o/r", 9)).toThrow("Could not resolve");
  });
});

describe("key", () => {
  test("moves with the head and with the newest comment or review", () => {
    const v = parseContext(reply(), "o/r", 7).value;
    const key = contextKeyOf(v.headSha, v.threads, v.reviews);
    expect(key.startsWith(SHA_A + ":")).toBe(true);
    expect(key.endsWith("2026-01-02T12:00:00Z")).toBe(true);
    expect(contextKeyOf(SHA_B, v.threads, v.reviews)).not.toBe(key);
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

const bundle = (over: Partial<PrContext> = {}): PrContext => {
  const raw = parseContext(reply(), "o/r", 7).value;
  const { rows, ...rest } = raw;

  return { ...rest, rows: rows.map((r) => ({ name: r.name, bucket: r.bucket, link: r.link })), builtAt: 1_000, key: "k", failing: [{ name: "build", state: "FAILURE", link: "l", logTail: "boom" }], conflict: { known: true, behind: 0, ahead: 1, conflicts: false, files: [] }, ...over };
};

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

  test("compact view cuts long bodies, full keeps them", () => {
    const long = bundle({ threads: [{ ...b.threads[0]!, comments: [{ ...b.threads[0]!.comments[0]!, body: "x".repeat(2000) }] }] });
    const compact = JSON.stringify(viewOf(long, { full: false, ageMs: 5000 }));
    const full = JSON.stringify(viewOf(long, { full: true, ageMs: 5000 }));
    expect(compact.length).toBeLessThan(full.length);
    expect(compact).toContain("--full");
    expect(full).toContain("x".repeat(2000));
  });

  test("text names the thread ids, the failing check and its age", () => {
    const text = renderContext(b, { full: false, ageMs: 5000 });
    expect(text).toContain("T1 src/a.ts:12 [bot]");
    expect(text).toContain("build (FAILURE)");
    expect(text).toContain("boom");
    expect(text).toContain("read 5s ago");
  });

  test("a stale bundle says why", () => {
    expect(renderContext(b, { full: false, ageMs: 600_000, note: "stale: rate limited" })).toContain("(stale: rate limited)");
  });

  test("readBundle round-trips and refuses another version or a broken file", () => {
    expect(readBundle(JSON.stringify(b))).toEqual(b);
    expect(readBundle(JSON.stringify({ ...b, v: 99 }))).toBeUndefined();
    // a version-1 file has neither rows nor requested: it is rebuilt, never read
    expect(readBundle(JSON.stringify({ ...b, v: 1, rows: undefined, requested: undefined }))).toBeUndefined();
    expect(readBundle(JSON.stringify({ ...b, rows: undefined }))).toBeUndefined();
    expect(readBundle("{")).toBeUndefined();
  });
});
