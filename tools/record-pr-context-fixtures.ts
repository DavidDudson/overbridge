/**
 * Records what the TypeScript PR context parser and `statusOf` print for fixed inputs into
 * `crates/ob-gh/tests/fixtures/pr-context.json`, which the Rust tests replay. Run: `bun tools/record-pr-context-fixtures.ts`.
 */
import { parseContext, type PrContext } from "../src/pr-context";
import { statusOf, WatchState } from "../src/pr-status";
import type { JsonObject } from "../src/json";

const user = (login: string) => ({ __typename: "User", login });
const bot = (login: string) => ({ __typename: "Bot", login });

const comment = (id: string, author: JsonObject | null, body: string, at: string) => ({ id, body, createdAt: at, updatedAt: at, diffHunk: "@@ -1 +1 @@\n-a\n+b", author });

const thread = (id: string, over: JsonObject = {}, comments: JsonObject[] = [comment("c" + id, user("alice"), "please fix\nsecond line", "2026-03-01T10:00:00Z")]) => ({ id, isResolved: false, isOutdated: false, path: "src/a.ts", line: 7, originalLine: 5, comments: { pageInfo: { hasNextPage: false }, nodes: comments }, ...over });

const run = (name: string, status: string, conclusion: string | null, started: string | null, url = "https://github.com/o/r/actions/runs/9/job/11") => ({ __typename: "CheckRun", name, status, conclusion, detailsUrl: url, startedAt: started });

const pull = (over: JsonObject = {}, ctx: JsonObject[] = [run("build", "COMPLETED", "SUCCESS", "2026-03-01T09:00:00Z")], threads: JsonObject[] = []): JsonObject => ({
  title: "feat: x", state: "OPEN", url: "https://github.com/o/r/pull/5", headRefOid: "a".repeat(40), baseRefName: "main", baseRefOid: "b".repeat(40), mergeable: "MERGEABLE", mergeStateStatus: "CLEAN", updatedAt: "2026-03-01T11:00:00Z",
  reviewThreads: { pageInfo: { hasNextPage: false }, nodes: threads },
  reviews: { pageInfo: { hasPreviousPage: false }, nodes: [] },
  reviewRequests: { pageInfo: { hasNextPage: false }, nodes: [] },
  commits: { nodes: [{ commit: { statusCheckRollup: { contexts: { pageInfo: { hasNextPage: false }, nodes: ctx } } } }] },
  ...over,
});

const reply = (p: JsonObject | null, errors?: JsonObject[]) => {
  const body: JsonObject = { data: { repository: { pullRequest: p }, rateLimit: { cost: 1, remaining: 4000, resetAt: "2099-01-01T00:00:00Z" } } };

  if (errors) body.errors = errors;

  return JSON.stringify(body);
};

const attempt = <T>(f: () => T) => {
  try {
    return { ok: f() };
  } catch (e) {
    return { error: e instanceof Error ? e.message : String(e) };
  }
};

const PARSES: [string, string][] = [
  ["plain", reply(pull())],
  ["threads and reviews", reply(pull({
    reviews: { pageInfo: { hasPreviousPage: true }, nodes: [{ id: "r1", state: "APPROVED", body: "ok", submittedAt: "2026-03-02T00:00:00Z", author: user("bob") }, { id: "r2", state: "PENDING", body: "draft", submittedAt: "", author: user("me") }, { id: "r3", state: "COMMENTED", body: "", submittedAt: "2026-03-03T00:00:00Z", author: null }] },
    reviewRequests: { pageInfo: { hasNextPage: false }, nodes: [{ requestedReviewer: bot("copilot") }, { requestedReviewer: { __typename: "Team", name: "core" } }, { requestedReviewer: null }] },
  }, undefined, [thread("t1"), thread("t2", { isResolved: true }), thread("t3", { line: null, isOutdated: true }, [comment("c9", bot("coderabbit"), "bot says", "2026-03-04T00:00:00Z"), comment("c10", null, "ghost reply", "2026-03-05T00:00:00Z")]), thread("t4", { comments: { pageInfo: { hasNextPage: true }, nodes: [] } }, [])]))],
  ["cut short", reply(pull({ reviewThreads: { pageInfo: { hasNextPage: true }, nodes: [] } }))],
  ["rerun keeps newest", reply(pull({}, [run("test", "COMPLETED", "FAILURE", "2026-03-01T08:00:00Z"), run("test", "COMPLETED", "SUCCESS", "2026-03-01T09:00:00Z"), run("lint", "IN_PROGRESS", null, null), { __typename: "StatusContext", context: "ci/legacy", state: "FAILURE", targetUrl: "https://ci/1" }, run("skip", "COMPLETED", "SKIPPED", "2026-03-01T07:00:00Z"), run("gone", "COMPLETED", "CANCELLED", "2026-03-01T07:00:00Z")]))],
  ["no checks", reply(pull({}, []))],
  ["too many checks", reply(pull({ commits: { nodes: [{ commit: { statusCheckRollup: { contexts: { pageInfo: { hasNextPage: true }, nodes: [run("a", "COMPLETED", "SUCCESS", "1")] } } } }] } }))],
  ["no PR", reply(null)],
  ["error", reply(null, [{ message: "Could not resolve to a Repository" }])],
];


const parses = PARSES.map(([name, text]) => {
  const out = attempt(() => {
    const { value } = parseContext(text, "o/r", 5);

    return value;
  });

  return { name, reply: text, expected: out };
});

const base = (): PrContext => ({ ...parseContext(reply(pull()), "o/r", 5).value, rows: [], failing: [], conflict: { known: true, behind: 0, ahead: 2, conflicts: false, files: [] }, builtAt: 1000, key: "k" });

const failRow = (name: string, bucket: "fail" | "cancel", link: string, tail?: string) => ({ row: { name, bucket, link }, failing: tail === undefined ? { name, state: "FAILURE", link } : { name, state: "FAILURE", link, logTail: tail } });

const withFail = (b: PrContext, ...fs: ReturnType<typeof failRow>[]): PrContext => ({ ...b, checks: "FAILURE", rows: [...b.rows, ...fs.map((f) => f.row)], failing: fs.map((f) => f.failing) });

const th = (id: string, botOwned: boolean, body: string) => ({ id, path: "a.ts", line: 3, outdated: false, hunk: "h", author: "x", bot: botOwned, comments: [{ id: "c", author: "x", bot: botOwned, body, createdAt: "", updatedAt: "" }] });

interface Case { name: string; bundle: PrContext; facts: { repo: string; gates?: string; spent: Record<string, number>; watch: string; localHead?: string; fresh: boolean; ageMs: number; note?: string } }

const F = { repo: "ob", spent: {}, watch: "none", fresh: false, ageMs: 4400 };
const link = "https://github.com/o/r/actions/runs/9/job/11";
const b0 = base();
const pass = { name: "build", bucket: "pass" as const, link };

const CASES: Case[] = [
  { name: "ready", bundle: { ...b0, rows: [pass] }, facts: F },
  { name: "merged", bundle: { ...b0, state: "MERGED" }, facts: F },
  { name: "conflict", bundle: { ...b0, conflict: { known: true, behind: 3, ahead: 1, conflicts: true, files: ["a.ts", "b.ts"] } }, facts: F },
  { name: "dirty unknown", bundle: { ...b0, mergeStateStatus: "DIRTY", conflict: { known: false, reason: "x" } }, facts: F },
  { name: "behind", bundle: { ...b0, mergeStateStatus: "BEHIND", conflict: { known: true, behind: 4, ahead: 0, conflicts: false, files: [] } }, facts: F },
  { name: "unpushed", bundle: b0, facts: { ...F, localHead: "c".repeat(40) } },
  { name: "pushed", bundle: b0, facts: { ...F, localHead: "a".repeat(40) } },
  { name: "infra rerun", bundle: withFail(b0, failRow("test (ubuntu)", "fail", link, "npm ERR! ECONNRESET")), facts: { ...F, spent: { "test (ubuntu)": 1 } } },
  { name: "infra spent", bundle: withFail(b0, failRow("it's", "fail", link, "ETIMEDOUT")), facts: { ...F, spent: { "it's": 2 } } },
  { name: "real failure", bundle: withFail(b0, failRow("lint", "fail", link, Array.from({ length: 30 }, (_, i) => "line " + i).join("\n")), failRow("gone", "cancel", "https://x")), facts: F },
  { name: "bot threads", bundle: { ...b0, threads: [th("t1", true, "\n\nfirst real line"), th("t2", false, "x".repeat(200))] }, facts: F },
  { name: "human threads", bundle: { ...b0, threads: [th("t2", false, "human")] }, facts: F },
  { name: "changes requested", bundle: { ...b0, reviews: [{ id: "1", author: "bob", bot: false, state: "CHANGES_REQUESTED", body: "", submittedAt: "1" }, { id: "2", author: "bob", bot: false, state: "COMMENTED", body: "", submittedAt: "2" }, { id: "3", author: "cr", bot: true, state: "APPROVED", body: "", submittedAt: "3" }] }, facts: F },
  { name: "waiting", bundle: { ...b0, rows: [{ name: "slow", bucket: "pending", link }, { name: "Gate/final", bucket: "pending", link }], requested: [{ login: "copilot", bot: true }], mergeStateStatus: "UNKNOWN" }, facts: { ...F, gates: "^gate", watch: "watching" } },
  { name: "stale refresh", bundle: b0, facts: { ...F, note: "stale: rate limit reached" } },
  { name: "stale fresh", bundle: b0, facts: { ...F, fresh: true, note: "stale: boom" } },
  { name: "truncated", bundle: { ...b0, truncated: ["threads", "checks"] }, facts: F },
  { name: "blocked", bundle: { ...b0, mergeStateStatus: "BLOCKED" }, facts: { ...F, watch: "paused", ageMs: 90_400 } },
];

const cases = CASES.map((c) => {
  // SAFETY: the fact names are the WatchState values the cases above use
  const status = statusOf(c.bundle, { repo: c.facts.repo, gates: c.facts.gates === undefined ? undefined : new RegExp(c.facts.gates, "i"), rerunsSpent: (n) => c.facts.spent[n] ?? 0, watch: c.facts.watch as WatchState, localHead: c.facts.localHead, fresh: c.facts.fresh, ageMs: c.facts.ageMs, note: c.facts.note });

  return { ...c, expected: status };
});

const path = import.meta.dir + "/../crates/ob-gh/tests/fixtures/pr-context.json";

await Bun.write(path, JSON.stringify({ parses, cases }, null, 1) + "\n");

console.log("wrote", path, parses.length, "parses", cases.length, "cases");
