import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { JsonObject, JsonValue } from "../src/json";
import { buildBatchQuery, type GhRun, isSettled, mapPr, parseBatch, PR_SETTLED_TTL_MS, PR_TTL_MS, PrBatcher, ttlFor } from "../src/pr-batch";
import { ownerRepo } from "../src/repo-slug";
import { withState } from "../src/state";
import { cachedClaimedPrs, claimedPrs } from "../src/server-prs";
import type { PrView } from "../src/top";

const URL = "https://github.com/o/r/pull/3";
const REVIEW = { author: { login: "copilot-pull-request-reviewer" }, state: "COMMENTED", submittedAt: "2026-06-01T10:00:00Z", url: `${URL}#r1` };
const RABBIT = { author: { login: "coderabbitai" }, body: "summary", createdAt: "2026-06-01T09:00:00Z", url: `${URL}#c1` };
const CHECK = { name: "build", status: "COMPLETED", conclusion: "SUCCESS", detailsUrl: "https://ci/1" };
const STATUS = { context: "coderabbitai", state: "SUCCESS", targetUrl: "https://rabbit/1" };

/** What `gh pr view --json ...` prints for the PR, and what the threads query prints. */
const threadsJson = JSON.stringify({
  data: { repository: { pullRequest: { reviewThreads: { nodes: [
    { isResolved: false, comments: { nodes: [{ author: { login: "coderabbitai" } }] } },
    { isResolved: true, comments: { nodes: [{ author: { login: "coderabbitai" } }] } },
    { isResolved: false, comments: { nodes: [{ author: { login: "someone" } }] } },
  ] } } } },
});

/** The same PR as one node of the batched reply. */
const node = {
  url: URL,
  title: "Add dark mode",
  isDraft: false,
  updatedAt: "2026-06-01T11:00:00Z",
  state: "OPEN",
  headRefOid: "abc",
  mergeable: "MERGEABLE",
  mergeStateStatus: "CLEAN",
  reviewRequests: { nodes: [{ requestedReviewer: { __typename: "Bot", login: "copilot-pull-request-reviewer" } }] },
  latestReviews: { nodes: [REVIEW] },
  comments: { nodes: [RABBIT] },
  reviewThreads: { nodes: JSON.parse(threadsJson).data.repository.pullRequest.reviewThreads.nodes },
  commits: { nodes: [{ commit: { statusCheckRollup: { contexts: { nodes: [{ __typename: "CheckRun", ...CHECK }, { __typename: "StatusContext", ...STATUS }] } } } }] },
};

const reply = (prs: Record<number, JsonValue>, cost = 1) => JSON.stringify({ data: { rateLimit: { cost }, repository: Object.fromEntries(Object.entries(prs).map(([n, v]) => [`p${n}`, v])) } });

describe("PR batch mapping", () => {
  test("dates the head push from the first check run on it when that is later than the commit", () => {
    const pushed = (committedDate: string, startedAt: string[]) => mapPr({ ...node, commits: { nodes: [{ commit: { committedDate, statusCheckRollup: { contexts: { nodes: startedAt.map((s) => ({ __typename: "CheckRun", name: "ci", status: "COMPLETED", conclusion: "SUCCESS", startedAt: s })) } } } }] } }).headPushedAt;
    expect(pushed("2026-06-01T10:00:00Z", ["2026-06-04T09:00:00Z", "2026-06-04T08:00:00Z"])).toBe("2026-06-04T08:00:00Z");
    expect(pushed("2026-06-01T10:00:00Z", ["2026-05-30T08:00:00Z"])).toBe("2026-06-01T10:00:00Z");
  });

  test("reads the review decision, empty when none is required, and the human threads", () => {
    expect(mapPr({ ...node, reviewDecision: "CHANGES_REQUESTED" })).toMatchObject({ reviewDecision: "CHANGES_REQUESTED", humanUnresolved: 1 });
    expect(mapPr({ ...node, reviewDecision: null }).reviewDecision).toBe("");
    expect(mapPr({ ...node, commits: { nodes: [{ commit: { committedDate: "2026-06-01T10:00:00Z", statusCheckRollup: null } }] } }).headPushedAt).toBe("2026-06-01T10:00:00Z");
    expect(buildBatchQuery([1])).toContain("reviewDecision");
  });
  test("query aliases every PR and names the cost", () => {
    const q = buildBatchQuery([3, 9]);
    expect(q).toContain("p3:pullRequest(number:3){...F}");
    expect(q).toContain("p9:pullRequest(number:9){...F}");
    expect(q).toContain("rateLimit{cost");
  });

  test("a PR with no commit rollup maps to no checks", () => {
    expect(mapPr({ ...node, commits: { nodes: [{ commit: { statusCheckRollup: null } }] } }).statusCheckRollup).toEqual([]);
  });

  test("Team and deleted-user reviewers", () => {
    const m = mapPr({ ...node, reviewRequests: { nodes: [{ requestedReviewer: { __typename: "Team", name: "core" } }, { requestedReviewer: null }] } });
    expect(m.reviewRequests).toEqual([{ name: "core" }]);
  });

  test("a non-NOT_FOUND error on one PR fails the call instead of reading as a missing PR", () => {
    const body = JSON.stringify({ data: { repository: { p3: null } }, errors: [{ type: "RESOURCE_LIMITS_EXCEEDED", path: ["repository", "p3"], message: "timeout" }] });
    expect(() => parseBatch(body, [3])).toThrow("timeout");
  });

  test("a deleted PR is null and the call still reads; a reply with no repository fails", () => {
    const r = parseBatch(JSON.stringify({ data: { repository: { p3: null, p4: node } }, errors: [{ type: "NOT_FOUND", path: ["repository", "p3"] }] }), [3, 4]);
    expect(r.prs[3]).toBeNull();
    expect(r.prs[4]?.url).toBe(URL);
    expect(() => parseBatch(JSON.stringify({ errors: [{ message: "Bad credentials" }] }), [3])).toThrow("Bad credentials");
    expect(() => parseBatch("oops", [3])).toThrow("not JSON");
  });

  test("a PR whose comments, reviews, review requests or labels the query cut short is read directly", () => {
    const cut = (extra: JsonObject) => parseBatch(JSON.stringify({ data: { repository: { p3: { ...node, ...extra } } } }), [3]).prs[3];
    expect(cut({ comments: { ...node.comments, pageInfo: { hasPreviousPage: true } } })).toBeUndefined();
    expect(cut({ latestReviews: { ...node.latestReviews, pageInfo: { hasNextPage: true } } })).toBeUndefined();
    expect(cut({ reviewRequests: { ...node.reviewRequests, pageInfo: { hasNextPage: true } } })).toBeUndefined();
    expect(cut({ labels: { nodes: [], pageInfo: { hasNextPage: true } } })).toBeUndefined();
    expect(cut({})).toBeTruthy();
  });

  test("owner/repo from ssh and https remotes", () => {
    expect(ownerRepo("git@github.com:o/r.git")).toBe("o/r");
    expect(ownerRepo("https://github.com/o/r")).toBe("o/r");
    expect(ownerRepo("git@gitlab.com:o/r.git")).toBeUndefined();
  });
});

describe("PrBatcher", () => {
  const fakeRun = (log: string[][]): GhRun => async (args) => {
    log.push(args);
    const numbers = [...args.join(" ").matchAll(/pullRequest\(number:(\d+)\)/g)].map((m) => Number(m[1]));

    return { stdout: reply(Object.fromEntries(numbers.map((n) => [n, node])), 2), stderr: "", code: 0 };
  };

  test("10 workspaces on one repo asking together cause one call", async () => {
    const calls: string[][] = [];
    const b = new PrBatcher({ run: fakeRun(calls), sleep: () => Promise.resolve() });
    const got = await Promise.all(Array.from({ length: 10 }, (_, i) => b.get("o/r", [100 + i])));
    expect(calls).toHaveLength(1);

    for (const g of got) expect(Object.keys(g.prs)).toHaveLength(10);
    expect(b.stats()).toMatchObject({ calls: 1, prs: 10, points: 2 });
    // inside the TTL the next window costs nothing
    await b.get("o/r", [103]);
    expect(calls).toHaveLength(1);
  });

  test("onViews sees each fetched batch once, and a throwing callback does not fail the read", async () => {
    const seen: [string, number[]][] = [];
    const b = new PrBatcher({ run: fakeRun([]), sleep: () => Promise.resolve(), onViews: (repo, prs) => seen.push([repo, Object.keys(prs).map(Number)]) });
    await b.get("o/r", [100, 101]);
    await b.get("o/r", [100]);
    expect(seen).toEqual([["o/r", [100, 101]]]);

    const bad = new PrBatcher({
      run: fakeRun([]),
      sleep: () => Promise.resolve(),
      onViews: () => {
        throw new Error("boom");
      },
    });

    expect(Object.keys((await bad.get("o/r", [1])).prs)).toEqual(["1"]);
  });

  test("one call reads every claimed PR of the repo, so workspaces arriving later hit the cache", async () => {
    const calls: string[][] = [];
    const b = new PrBatcher({ run: fakeRun(calls), sleep: () => Promise.resolve(), claimed: () => [1, 2, 3, 4, 5] });
    await b.get("o/r", [1]);
    const later = await b.get("o/r", [5]);
    expect(calls).toHaveLength(1);
    expect(later.prs[5]).toBeTruthy();
  });

  test("more PRs than the query holds are paged", async () => {
    const calls: string[][] = [];
    const b = new PrBatcher({ run: fakeRun(calls), sleep: () => Promise.resolve(), perQuery: 20, claimed: () => Array.from({ length: 45 }, (_, i) => i + 1) });
    const { prs } = await b.get("o/r", [1]);
    expect(calls).toHaveLength(3);
    expect(Object.keys(prs)).toHaveLength(45);
  });

  test("repos do not share a call", async () => {
    const calls: string[][] = [];
    const b = new PrBatcher({ run: fakeRun(calls), sleep: () => Promise.resolve() });
    await Promise.all([b.get("o/a", [1]), b.get("o/b", [1])]);
    expect(calls).toHaveLength(2);
  });

  test("a PR opened after the last read triggers one more call", async () => {
    const calls: string[][] = [];
    const b = new PrBatcher({ run: fakeRun(calls), sleep: () => Promise.resolve() });
    await b.get("o/r", [1]);
    const g = await b.get("o/r", [1, 2]);
    expect(calls).toHaveLength(2);
    expect(g.prs[2]).toBeTruthy();
  });

  test("a failed call rejects with nothing cached, and serves the old reply once one exists", async () => {
    let fail = true;
    const b = new PrBatcher({ sleep: () => Promise.resolve(), run: async (a) => (fail ? { stdout: "", stderr: "HTTP 502", code: 1 } : fakeRun([])(a)) });
    await expect(b.get("o/r", [1])).rejects.toThrow("not JSON: HTTP 502");
    fail = false;
    // the failed key is backing off: wait it out by forcing
    expect((await b.get("o/r", [1], { force: true })).prs[1]).toBeTruthy();
    fail = true;
    const stale = await b.get("o/r", [1], { force: true });
    expect(stale.prs[1]).toBeTruthy();
    expect(stale.error).toContain("502");
  });
});

describe("claimedPrs", () => {
  let tmp: string;
  const saved = process.env.OVERBRIDGE_ROOT;
  beforeEach(() => {
    tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-prf-")));
    process.env.OVERBRIDGE_ROOT = tmp;
    writeFileSync(join(tmp, "repos.toml"), '[repos.gh]\nurl = "git@github.com:o/r.git"\n[repos.lab]\nurl = "git@gitlab.com:o/x.git"\n');
    // a stack of PRs 7, 8, 9 in repo gh
    mkdirSync(join(tmp, ".bare", "gh.git"), { recursive: true });
    const layer = (branch: string, n: number) => ({ branch, pullRequest: { number: n } });
    writeFileSync(join(tmp, ".bare", "gh.git", "gh-stack"), JSON.stringify({ stacks: [{ trunk: { branch: "main" }, branches: [layer("a", 7), layer("b", 8), layer("c", 9)] }] }));
    withState((s) => {
      s.workspaces.w4 = { created: "now", iceboxed: { since: "now" }, repos: { gh: { branch: "z", pr: 99 } } };
      s.workspaces.w1 = { created: "now", repos: { gh: { branch: "b", pr: 8 }, lab: { branch: "x", pr: 1 } } };
      s.workspaces.w2 = { created: "now", repos: { gh: { branch: "feat", pr: 3 } } };
      s.workspaces.w3 = { created: "now", repos: { gh: { branch: "feat3", pr: 3 } } };
    });
  });
  afterEach(() => {
    saved === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved);
    rmSync(tmp, { recursive: true, force: true });
  });

  test("claimedPrs is the union across workspaces, with every layer of a stack, and skips non-GitHub repos and iceboxed workspaces", () => {
    expect(claimedPrs("o/r").sort((a, b) => a - b)).toEqual([3, 7, 8, 9]);
  });

  test("cachedClaimedPrs reads state once per ttl for every repo, then again once it is old", () => {
    let t = 0;
    const get = cachedClaimedPrs(1000, () => t);
    expect(get("o/r").sort((a, b) => a - b)).toEqual([3, 7, 8, 9]);
    withState((s) => {
      s.workspaces.w2!.repos.gh = { branch: "feat", pr: 4 };
    });
    t = 999;
    expect(get("o/r")).toContain(3);
    expect(get("o/none")).toEqual([]);
    t = 1000;
    expect(get("o/r")).toContain(4);
  });

});

describe("settled TTL", () => {
  const open = (over: Partial<PrView> = {}): PrView => ({ url: "https://github.com/o/r/pull/1", state: "OPEN", mergeable: "MERGEABLE", headRefOid: "abc", statusCheckRollup: [{ status: "COMPLETED", conclusion: "SUCCESS" }], ...over });

  test("a PR waiting on nothing is settled; running checks, unknown mergeability or a bot review in flight are not", () => {
    expect(isSettled(null)).toBe(true);
    expect(isSettled(undefined)).toBe(false);
    expect(isSettled(open({ state: "MERGED", statusCheckRollup: [{ status: "IN_PROGRESS" }] }))).toBe(true);
    expect(isSettled(open())).toBe(true);
    expect(isSettled(open({ statusCheckRollup: [{ status: "QUEUED" }] }))).toBe(false);
    expect(isSettled(open({ statusCheckRollup: [{ state: "PENDING" }] }))).toBe(false);
    expect(isSettled(open({ statusCheckRollup: [{ state: "SUCCESS" }] }))).toBe(true);
    expect(isSettled(open({ mergeable: "UNKNOWN" }))).toBe(false);
    expect(isSettled(open({ reviewRequests: [{ login: "Copilot" }] }))).toBe(false);
    expect(isSettled(open({ statusCheckRollup: [] }))).toBe(false);
  });

  test("the long TTL needs every PR settled and every caller's HEAD on its PR's head", () => {
    expect(ttlFor(undefined)).toBe(PR_TTL_MS);
    expect(ttlFor({})).toBe(PR_TTL_MS);
    expect(ttlFor({ 1: open(), 2: null })).toBe(PR_SETTLED_TTL_MS);
    expect(ttlFor({ 1: open(), 2: open({ statusCheckRollup: [{ status: "IN_PROGRESS" }] }) })).toBe(PR_TTL_MS);
    expect(ttlFor({ 1: open() }, { 1: "abc" })).toBe(PR_SETTLED_TTL_MS);
    expect(ttlFor({ 1: open() }, { 1: "new" })).toBe(PR_TTL_MS);
  });

  test("the batch view carries labels and the author, and no author for a deleted user", () => {
    const node = { url: "u", labels: { nodes: [{ name: "p1" }, {}] }, author: { login: "me" } };
    expect(mapPr(node)).toMatchObject({ author: { login: "me" }, labels: [{ name: "p1" }] });
    expect(mapPr({ ...node, author: null }).author).toBeUndefined();
  });

  test("a settled reply is served past the short TTL", async () => {
    let t = 0;
    let calls = 0;
    const node = { url: "https://github.com/o/r/pull/1", state: "OPEN", mergeable: "MERGEABLE", headRefOid: "abc", commits: { nodes: [{ commit: { statusCheckRollup: { contexts: { nodes: [{ __typename: "CheckRun", name: "b", status: "COMPLETED", conclusion: "SUCCESS" }] } } } }] } };

    const run: GhRun = async () => {
      calls++;

      return { stdout: JSON.stringify({ data: { repository: { p1: node } } }), stderr: "", code: 0 };
    };

    const b = new PrBatcher({ run, sleep: async () => undefined, now: () => t });
    await b.get("o/r", [1], { heads: { 1: "abc" } });
    t = PR_TTL_MS + 1;
    await b.get("o/r", [1], { heads: { 1: "abc" } });
    expect(calls).toBe(1);
    await b.get("o/r", [1], { heads: { 1: "pushed" } });
    expect(calls).toBe(2);
  });
});
