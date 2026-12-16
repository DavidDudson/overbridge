/**
 * Records what the TypeScript full read of the PR lists (`readMyPrs`, `readReviews`, `gateRows`, `carrySeenAt`) builds from fixed
 * GraphQL replies, for the Rust port in `crates/ob-gh`. `tools/record-prlist-fixtures.ts` writes it to `crates/ob-gh/tests/fixtures/prlist-read.json`.
 */
import { gateRows } from "../src/ci-gate";
import { PR_FRAGMENT } from "../src/pr-batch";
import type { PrRow } from "../src/pr-rows";
import { detailCommand, graphqlCommand, MERGED_WINDOW_MS, mergedQuery, readMyPrs } from "../src/prs-refresh";
import { reviewQuery } from "../src/review-batch";
import { readReviews } from "../src/prlist-refresh";
import { carrySeenAt } from "../src/silence";
import type { RunResult } from "../src/util";
import type { JsonObject, JsonValue } from "../src/json";

/** The clock the recorded reads run at: 2026-03-10T12:30:15.250Z. */
export const NOW = Date.UTC(2026, 2, 10, 12, 30, 15, 250);

interface Reply { ok: boolean; stdout: string; stderr: string }

const good = (body: JsonValue): Reply => ({ ok: true, stdout: JSON.stringify(body), stderr: "" });
const failed = (stderr: string): Reply => ({ ok: false, stdout: "", stderr });
const asResult = (r: Reply): RunResult => ({ ok: r.ok, code: r.ok ? 0 : 1, stdout: r.stdout, stderr: r.stderr });

const rows = <T>(value: T): T => JSON.parse(JSON.stringify(value));

const attempt = async <T>(f: () => Promise<T> | T) => {
  try {
    return { ok: rows(await f()) };
  } catch (e) {
    return { error: e instanceof Error ? e.message : String(e) };
  }
};

const page = (more = false) => ({ hasNextPage: more });
const conn = (nodes: JsonValue[], more = false) => ({ pageInfo: page(more), nodes });
const run = (name: string, status: string, conclusion: string | null, startedAt = "2026-03-10T10:00:10Z") => ({ __typename: "CheckRun", name, status, conclusion, detailsUrl: "https://ci/" + name, startedAt, completedAt: null });
const stat = (context: string, state: string) => ({ __typename: "StatusContext", context, state, targetUrl: "https://status/" + context });
const person = (login: string | null, type = "User") => (login === null ? null : { __typename: type, login });
const thread = (login: string | null, resolved: boolean, type = "User") => ({ isResolved: resolved, comments: { nodes: [{ author: person(login, type) }] } });
const review = (login: string, state: string, submittedAt: string, type = "Bot") => ({ author: person(login, type), state, submittedAt, url: "https://github.com/o/r/pull/1#review-" + login });
const comment = (login: string, body: string, createdAt: string, type = "Bot") => ({ author: person(login, type), body, createdAt, url: "https://github.com/o/r/pull/1#comment-" + createdAt });

type Rollup = { state: string; contexts: JsonValue[]; more?: boolean } | null;

const CLEAN: Rollup = { state: "SUCCESS", contexts: [run("build", "COMPLETED", "SUCCESS")] };

/** One detail node, a clean open PR unless `over` changes it. */
const detail = (n: number, over: JsonObject = {}, rollup: Rollup = CLEAN) => ({
  id: "PR_" + n,
  number: n,
  url: "https://github.com/o/r/pull/" + n,
  title: "Title " + n,
  isDraft: false,
  updatedAt: "2026-03-0" + (n % 9 || 1) + "T08:00:00Z",
  state: "OPEN",
  headRefOid: "sha" + n,
  headRefName: "feat/" + n,
  baseRefName: "main",
  isCrossRepository: false,
  mergeable: "MERGEABLE",
  mergeStateStatus: "CLEAN",
  reviewDecision: null,
  author: { login: "me" },
  labels: conn([]),
  reviewRequests: conn([]),
  latestReviews: conn([]),
  comments: { pageInfo: { hasPreviousPage: false }, nodes: [] },
  reviewThreads: conn([]),
  commits: { nodes: [{ commit: { committedDate: "2026-03-09T09:00:00Z", statusCheckRollup: rollup === null ? null : { state: rollup.state, contexts: conn(rollup.contexts, rollup.more) } } }] },
  isInMergeQueue: false,
  autoMergeRequest: null,
  repository: { nameWithOwner: "o/r" },
  ...over,
});

const searchReply = (ids: string[], recent: JsonValue[] = []) => good({ data: { search: { nodes: ids.map((id) => ({ id })) }, recent: { nodes: recent } } });
const detailsReply = (nodes: JsonValue[]) => good({ data: { nodes } });

const merged = (n: number, over: JsonObject = {}) => ({
  number: n,
  url: "https://github.com/o/r/pull/" + n,
  title: "Merged " + n,
  state: "MERGED",
  updatedAt: "2026-03-09T20:00:00Z",
  mergedAt: "2026-03-09T19:00:00Z",
  author: { login: "me" },
  repository: { nameWithOwner: "o/r" },
  ...over,
});

interface PrsCase {
  name: string;
  orgs: string[];
  pageSize: number;
  search: Reply;
  /** The replies of each detail call by its ids, in the order they are given when the call repeats. */
  details: { ids: string[]; replies: Reply[] }[];
}

const idsOf = (from: number, count: number) => Array.from({ length: count }, (_, i) => "PR_" + (from + i));

const noisy = detail(56, {
  title: "Control \x1b[31mred\x07 title\x85",
  author: null,
  isDraft: true,
  isCrossRepository: true,
  isInMergeQueue: true,
  autoMergeRequest: { enabledAt: "2026-03-09T00:00:00Z" },
  reviewDecision: "APPROVED",
  mergeable: "UNKNOWN",
  mergeStateStatus: "BEHIND",
  repository: { nameWithOwner: "o/r\x1b[0m" },
});

const PRS: PrsCase[] = [
  {
    name: "failing, pending and clean checks",
    orgs: [],
    pageSize: 100,
    search: searchReply(["PR_1", "PR_2", "PR_3", "PR_4"]),
    details: [
      {
        ids: ["PR_1", "PR_2", "PR_3", "PR_4"],
        replies: [
          detailsReply([
            detail(1, { reviewDecision: "CHANGES_REQUESTED", mergeStateStatus: "BLOCKED", mergeable: "CONFLICTING" }, { state: "FAILURE", contexts: [run("test", "COMPLETED", "FAILURE"), run("lint", "COMPLETED", "TIMED_OUT"), run("test", "COMPLETED", "ACTION_REQUIRED"), run("build", "COMPLETED", "SUCCESS"), stat("ci/deploy", "ERROR"), stat("ci/ok", "SUCCESS"), run("slow", "IN_PROGRESS", "FAILURE")] }),
            detail(2, {}, { state: "PENDING", contexts: [run("unit", "IN_PROGRESS", null, "2026-03-10T11:00:00Z"), run("e2e", "QUEUED", null), run("unit", "QUEUED", null), stat("ci/slow", "PENDING"), stat("ci/exp", "EXPECTED"), run("build", "COMPLETED", "SUCCESS", "2026-03-10T09:00:00Z")] }),
            detail(3, {}, { state: "SUCCESS", contexts: [run("build", "COMPLETED", "SUCCESS")] }),
            detail(4, { mergeable: "MERGEABLE", headRefName: "", baseRefName: null }, null),
          ]),
        ],
      },
    ],
  },
  {
    name: "bots, threads and activity",
    orgs: ["o"],
    pageSize: 20,
    search: searchReply(["PR_11", "PR_12", "PR_13"]),
    details: [
      {
        ids: ["PR_11", "PR_12", "PR_13"],
        replies: [
          detailsReply([
            detail(11, {
              latestReviews: conn([review("copilot-pull-request-reviewer", "COMMENTED", "2026-03-09T10:00:00Z"), review("coderabbitai", "CHANGES_REQUESTED", "2026-03-09T11:00:00Z"), review("alice", "APPROVED", "2026-03-09T12:00:00Z", "User")]),
              comments: { pageInfo: { hasPreviousPage: false }, nodes: [comment("coderabbitai", "summary", "2026-03-09T13:00:00Z"), comment("coderabbitai", "later", "2026-03-09T15:00:00Z"), comment("coderabbitai", "earlier", "2026-03-09T09:00:00Z"), comment("dependabot", "bump", "2026-03-08T00:00:00Z"), comment("bob", "bot-like human", "2026-03-09T16:00:00Z", "User"), comment("ghost", "no time", "")] },
              reviewThreads: conn([thread("copilot-pull-request-reviewer", false, "Bot"), thread("Copilot", false, "Bot"), thread("coderabbitai", false, "Bot"), thread("coderabbitai", true, "Bot"), thread("alice", false), thread("alice", false), thread("bob", true), thread("renovate[bot]", false), thread("release-bot", false), thread("github-actions", false), thread("someapp", false, "Bot"), thread(null, false), { isResolved: false, comments: { nodes: [] } }]),
              reviewRequests: conn([{ requestedReviewer: person("carol") }, { requestedReviewer: { __typename: "Team", name: "core" } }, { requestedReviewer: null }]),
            }),
            detail(12, {
              reviewRequests: conn([{ requestedReviewer: person("copilot-pull-request-reviewer", "Bot") }]),
              comments: { pageInfo: { hasPreviousPage: false }, nodes: [comment("coderabbitai", "Walkthrough", "2026-03-09T09:00:00Z"), comment("coderabbitai", "> rate limited by coderabbit.ai\n> Please wait; available in 56 minutes and 12 seconds.** retry", "2026-03-09T10:00:00Z"), comment("coderabbitai", "> rate limited by coderabbit.ai but no wait", "2026-03-09T10:30:00Z")] },
            }, { state: "PENDING", contexts: [run("CodeRabbit", "IN_PROGRESS", null), run("test", "COMPLETED", "SUCCESS")] }),
            detail(13, {}, { state: "SUCCESS", contexts: [run("CodeRabbit", "COMPLETED", "SKIPPED"), stat("ci/ok", "SUCCESS")] }),
          ]),
        ],
      },
    ],
  },
  {
    name: "a check list cut at the page and a PR with no commits",
    orgs: [],
    pageSize: 100,
    search: searchReply(["PR_31", "PR_32", "PR_33"]),
    details: [
      {
        ids: ["PR_31", "PR_32", "PR_33"],
        replies: [
          detailsReply([
            detail(31, {}, { state: "PENDING", contexts: [run("a", "IN_PROGRESS", null)], more: true }),
            detail(32, { commits: { nodes: [] } }),
            detail(33, {}, { state: "FAILURE", contexts: [run("z", "COMPLETED", "FAILURE")], more: true }),
          ]),
        ],
      },
    ],
  },
  {
    name: "recent merges",
    orgs: ["o", "p"],
    pageSize: 100,
    search: searchReply([], [merged(41), merged(42, { mergedAt: null }), merged(43, { state: "CLOSED" }), merged(44, { url: null }), merged(45, { author: null, title: "Gone\x1b[1m" }), {}, null, merged(46, { number: "x" })]),
    details: [],
  },
  {
    name: "nine PRs in three calls, a missing node and a foreign one",
    orgs: [],
    pageSize: 100,
    search: good({ data: { search: { nodes: [...idsOf(51, 9).map((id) => ({ id })), {}, null] }, recent: { nodes: [merged(60)] } } }),
    details: [
      { ids: idsOf(51, 4), replies: [detailsReply([detail(51), detail(52), null, {}])] },
      { ids: idsOf(55, 4), replies: [detailsReply([detail(55), noisy, detail(57), detail(58)])] },
      { ids: idsOf(59, 1), replies: [detailsReply([detail(59)])] },
    ],
  },
  {
    name: "seventeen PRs, two waves",
    orgs: [],
    pageSize: 100,
    search: searchReply(idsOf(100, 17)),
    details: [0, 4, 8, 12, 16].map((i) => ({ ids: idsOf(100 + i, Math.min(4, 17 - i)), replies: [detailsReply(idsOf(100 + i, Math.min(4, 17 - i)).map((_, j) => detail(100 + i + j)))] })),
  },
  {
    name: "a failed detail call is tried once more",
    orgs: [],
    pageSize: 100,
    search: searchReply(["PR_71", "PR_72", "PR_73", "PR_74", "PR_75"]),
    details: [
      { ids: idsOf(71, 4), replies: [failed("HTTP 502: Bad Gateway\nmore"), detailsReply([detail(71), detail(72), detail(73), detail(74)])] },
      { ids: ["PR_75"], replies: [detailsReply([detail(75)])] },
    ],
  },
  {
    name: "a detail call that fails twice fails the read",
    orgs: [],
    pageSize: 100,
    search: searchReply(["PR_81"]),
    details: [{ ids: ["PR_81"], replies: [failed("HTTP 504"), failed("HTTP 504 again")] }],
  },
  {
    name: "a detail reply with errors and no data is retried",
    orgs: [],
    pageSize: 100,
    search: searchReply(["PR_91"]),
    details: [{ ids: ["PR_91"], replies: [good({ errors: [{ message: "Something went wrong" }] }), detailsReply([detail(91)])] }],
  },
  {
    name: "a detail reply with data and errors is read",
    orgs: [],
    pageSize: 100,
    search: searchReply(["PR_95", "PR_96"]),
    details: [{ ids: ["PR_95", "PR_96"], replies: [{ ok: false, stdout: JSON.stringify({ data: { nodes: [detail(95), null] }, errors: [{ message: "Could not resolve" }] }), stderr: "gh: partial" }] }],
  },
  {
    name: "the search fails",
    orgs: [],
    pageSize: 100,
    search: failed("HTTP 401: Bad credentials\nmore"),
    details: [],
  },
  {
    name: "the search reply has errors and no data",
    orgs: [],
    pageSize: 100,
    search: good({ errors: [{ message: "Bad query" }] }),
    details: [],
  },
  {
    name: "the search reply has no search",
    orgs: [],
    pageSize: 100,
    search: good({ data: {} }),
    details: [],
  },
];

const withFixedClock = async <T>(f: () => Promise<T>): Promise<T> => {
  const real = Date.now;
  Date.now = () => NOW;

  try {
    return await f();
  } finally {
    Date.now = real;
  }
};

const arg = (cmd: string[], prefix: string) => cmd.find((a) => a.startsWith(prefix))?.slice(prefix.length) ?? "";

async function prsCase(c: PrsCase) {
  const calls: string[][] = [];
  const left = new Map(c.details.map((d) => [d.ids.join(","), [...d.replies]]));
  const sent: { q: string; m: string; query: string }[] = [];

  const runner = (cmd: string[]): RunResult => {
    const ids = cmd.flatMap((a) => (a.startsWith("ids[]=") ? [a.slice(6)] : []));

    if (cmd.some((a) => a.startsWith("query=query($ids"))) {
      calls.push(ids);
      const next = left.get(ids.join(","))?.shift();

      return next ? asResult(next) : asResult(failed("no scripted reply"));
    }

    sent.push({ q: arg(cmd, "q="), m: arg(cmd, "m="), query: arg(cmd, "query=") });

    return asResult(c.search);
  };

  const expected = await withFixedClock(() => attempt(() => readMyPrs(c.orgs, runner, c.pageSize)));

  return { ...c, now: NOW, expected, calls, searchVars: sent[0] ? { q: sent[0].q, m: sent[0].m } : null, searchQuery: sent[0]?.query ?? null };
}

const team = (org: string, slug: string) => ({ __typename: "Team", slug, organization: { login: org } });
const asked = (r: JsonValue) => ({ requestedReviewer: r });
const user = (login: string) => ({ __typename: "User", login });

/** One review search result. */
const rnode = (n: number, repo: string, over: JsonObject = {}, rollup: Rollup = CLEAN) => ({
  number: n,
  title: "Review " + n,
  url: "https://github.com/" + repo + "/pull/" + n,
  isDraft: false,
  updatedAt: "2026-03-0" + (n % 9 || 1) + "T08:00:00Z",
  mergeable: "MERGEABLE",
  reviewDecision: null,
  headRefOid: "rsha" + n,
  headRefName: "topic/" + n,
  baseRefName: "main",
  isCrossRepository: false,
  author: { login: "dev" },
  repository: { nameWithOwner: repo },
  reviewRequests: { nodes: [asked(user("me"))] },
  latestReviews: { nodes: [] },
  comments: { nodes: [] },
  reviewThreads: { nodes: [] },
  commits: { nodes: [{ commit: { statusCheckRollup: rollup === null ? null : { state: rollup.state, contexts: { pageInfo: page(rollup.more), nodes: rollup.contexts } } } }] },
  ...over,
});

const rsearch = (nodes: JsonValue[]) => good({ data: { search: { nodes } } });

interface ReviewCase {
  name: string;
  orgs: string[];
  pageSizes: number[];
  login: string;
  /** The reply of each search by its search string. */
  replies: { q: string; reply: Reply }[];
}

const search = (org: string | null) => "is:pr is:open archived:false review-requested:Me" + (org ? " org:" + org : "") + " sort:updated-desc";

const REVIEWS: ReviewCase[] = [
  {
    name: "two orgs: direct, team, duplicates and a foreign repo",
    orgs: ["acme", "Other"],
    pageSizes: [12, 7],
    login: "Me",
    replies: [
      {
        q: search("acme"),
        reply: rsearch([
          rnode(1, "acme/api", { updatedAt: "2026-03-05T08:00:00Z", reviewDecision: "REVIEW_REQUIRED" }),
          rnode(2, "acme/web", { updatedAt: "2026-03-07T08:00:00Z", reviewRequests: { nodes: [asked(team("acme", "core")), asked(team("acme", "web")), asked(null)] } }),
          rnode(3, "ACME/Thing", { updatedAt: "2026-03-06T08:00:00Z", reviewRequests: { nodes: [asked(team("acme", "core")), asked(user("ME"))] }, isCrossRepository: true }),
          rnode(4, "elsewhere/lib", { updatedAt: "2026-03-09T08:00:00Z" }),
          rnode(5, "acme/web", { updatedAt: "2026-03-04T08:00:00Z", isDraft: true, author: null, mergeable: "CONFLICTING", headRefOid: "", headRefName: null }, { state: "PENDING", contexts: [run("unit", "IN_PROGRESS", null), run("lint", "QUEUED", null), stat("ci/x", "EXPECTED"), run("done", "COMPLETED", "SUCCESS")] }),
          {},
          { number: 99 },
          { number: 98, repository: null },
        ]),
      },
      {
        q: search("Other"),
        reply: rsearch([
          rnode(1, "acme/api", { updatedAt: "2026-03-08T08:00:00Z", title: "Same PR, seen again" }),
          rnode(6, "other/x", { updatedAt: "2026-03-03T08:00:00Z", reviewRequests: { nodes: [asked(team("other", "all"))] } }, { state: "PENDING", contexts: [run("a", "IN_PROGRESS", null)], more: true }),
          rnode(7, "other/y", { updatedAt: "2026-03-03T08:00:00Z", reviewRequests: { nodes: [asked({ __typename: "Team", slug: "solo" })] } }, null),
          rnode(8, "other/z", {
            updatedAt: "2026-03-02T08:00:00Z",
            latestReviews: { nodes: [{ author: { login: "copilot-pull-request-reviewer" }, state: "CHANGES_REQUESTED", submittedAt: "2026-03-01T00:00:00Z", url: "https://r/1" }, { author: null, state: "APPROVED" }] },
            comments: { nodes: [{ author: { login: "coderabbitai" }, body: "rate limited by coderabbit.ai available in 3 hours and 5 minutes **x", createdAt: "2026-03-01T01:00:00Z", url: "https://c/1" }] },
            reviewThreads: { nodes: [thread("coderabbitai", false), thread("copilot", false), thread("coderabbitai", true), thread("alice", false)] },
            reviewRequests: { nodes: [asked({ __typename: "Bot", login: "copilot-pull-request-reviewer" })] },
          }, { state: "FAILURE", contexts: [run("CodeRabbit", "COMPLETED", "FAILURE"), stat("coderabbit/summary", "SUCCESS")] }),
        ]),
      },
    ],
  },
  {
    name: "no orgs: one search over every owner",
    orgs: [],
    pageSizes: [],
    login: "Me",
    replies: [{ q: search(null), reply: rsearch([rnode(1, "a/b", { updatedAt: "2026-03-02T08:00:00Z" }), rnode(2, "c/d", { updatedAt: "2026-03-02T08:00:00Z" }), rnode(3, "e/f", { updatedAt: "2026-03-01T08:00:00Z" })]) }],
  },
  {
    name: "a reply with no data is an empty list",
    orgs: [],
    pageSizes: [],
    login: "Me",
    replies: [{ q: search(null), reply: good({ errors: [{ message: "partial" }] }) }],
  },
  {
    name: "a search that fails fails the read",
    orgs: ["acme", "other"],
    pageSizes: [],
    login: "Me",
    replies: [
      { q: search("acme"), reply: rsearch([rnode(1, "acme/api")]) },
      { q: search("other"), reply: failed("HTTP 403: rate limited\nmore") },
    ],
  },
];

function reviewsCase(c: ReviewCase) {
  const calls: { q: string; query: string }[] = [];

  const runner = (cmd: string[]): RunResult => {
    const q = arg(cmd, "q=");
    calls.push({ q, query: arg(cmd, "query=") });
    const reply = c.replies.find((r) => r.q === q)?.reply;

    return reply ? asResult(reply) : asResult(failed("no scripted reply"));
  };

  let expected;

  try {
    expected = { ok: rows(readReviews(c.orgs, runner, c.pageSizes, c.login)) };
  } catch (e) {
    expected = { error: e instanceof Error ? e.message : String(e) };
  }

  return { ...c, expected, calls };
}

const row = (over: Partial<PrRow>): PrRow => ({ repo: "o/r", number: 1, title: "t", url: "https://github.com/o/r/pull/1", author: "me", draft: false, updatedAt: "2026-03-01T00:00:00Z", ci: "pending", bots: [], ...over });

const GATES = new Map([["o/r", "^deploy|^release$"], ["o/none", "^never$"]]);

const gateRowsList = [
  row({ number: 1, pending: ["deploy-prod", "release"] }),
  row({ number: 2, pending: ["deploy-prod", "unit"] }),
  row({ number: 3, pending: [] }),
  row({ number: 4, pending: ["deploy"], checksCut: true }),
  row({ number: 5, ci: "success", pending: ["deploy"] }),
  row({ number: 6, ci: "success", gated: true, pending: ["deploy"] }),
  row({ number: 7, ci: "success", gated: true, pending: ["unit"] }),
  row({ number: 8, repo: "o/other", pending: ["deploy"] }),
  row({ number: 9, repo: "O/R", pending: ["deploy"] }),
  row({ number: 10, repo: "o/none", pending: ["deploy"] }),
  row({ number: 11, gated: false, pending: ["deploy"] }),
  row({ number: 12, ci: "success", gated: true, pending: ["deploy"], checksCut: true }),
  row({ number: 13 }),
];

const gateCases = () => {
  const gateOf = (slug: string) => {
    const source = GATES.get(slug);

    return source === undefined ? undefined : new RegExp(source);
  };

  return { gates: Object.fromEntries(GATES), rows: rows(gateRowsList), expected: rows(gateRows(gateRowsList, gateOf)), noGates: rows(gateRows(gateRowsList, () => undefined)) };
};

const seenCases = () => {
  const mk = (url: string, extra: JsonObject = {}) => ({ url, title: url.slice(-1), ...extra });
  const previous = [mk("u1", { seenAt: "2026-03-01T00:00:00.000Z" }), mk("u2"), mk("u3", { seenAt: "" }), mk("u1", { seenAt: "2026-03-02T00:00:00.000Z" }), mk("u5", { seenAt: "2026-02-01T00:00:00.000Z" })];
  const current = [mk("u1"), mk("u2"), mk("u3"), mk("u4", { seenAt: "2025-01-01T00:00:00.000Z" }), mk("u5", { extra: 1, seenAt: "stale" }), mk("u6", { seenAt: undefined })];
  const now = new Date(NOW).toISOString();

  return { now, previous: rows(previous), rows: rows(current), expected: rows(carrySeenAt(current, previous, now)) };
};

export async function recordRead() {
  const prs = [];

  for (const c of PRS) prs.push(await prsCase(c));

  return {
    text: {
      now: NOW,
      fragment: PR_FRAGMENT,
      detailQuery: arg(detailCommand(["PR_1"]), "query="),
      searchQueries: [1, 5, 100].map((size) => ({ pageSize: size, expected: arg(graphqlCommand([], size, NOW), "query=") })),
      merged: [[], ["a"], ["a", "b"]].map((orgs) => ({ orgs, now: NOW, expected: mergedQuery(orgs, NOW) })),
      mergedWindowMs: MERGED_WINDOW_MS,
      reviewQueries: [1, 12, 50].map((size) => ({ pageSize: size, expected: reviewQuery(size) })),
    },
    prs,
    reviews: REVIEWS.map(reviewsCase),
    gates: gateCases(),
    seen: seenCases(),
  };
}
