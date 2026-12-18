import { describe, expect, test } from "bun:test";
import { ageText, buildHeadsQuery, buildItemsQuery, buildSearchQuery, defaultPolicy, GhBulk, type GhRun, type Held, isImmutable, itemLine, linkedLines, mapItem, Need, parseItems, ttlOf } from "../src/gh-bulk";
import { requestProblem, runGhRequest } from "../src/gh-bulk-api";
import type { JsonObject } from "../src/json";
import type { PrView } from "../src/top";

const REPO = "o/r";

const issueNode = (n: number, state = "OPEN"): JsonObject => ({ __typename: "Issue", number: n, title: "issue " + n, state, url: "https://x/" + n, labels: { nodes: [{ name: "bug" }] }, closedAt: state === "CLOSED" ? "2026-01-02T03:04:05Z" : null, closedByPullRequestsReferences: { nodes: [{ number: 900 + n, state: "MERGED" }] } });

const prNode = (n: number, o: JsonObject = {}): JsonObject => ({
  __typename: "PullRequest",
  number: n,
  title: "pr " + n,
  state: "OPEN",
  url: "https://x/p" + n,
  isDraft: false,
  headRefName: "b" + n,
  baseRefName: "main",
  headRefOid: "a".repeat(40),
  mergeable: "MERGEABLE",
  mergeStateStatus: "CLEAN",
  reviewDecision: null,
  labels: { nodes: [] },
  closingIssuesReferences: { nodes: [{ number: 1 }] },
  reviewThreads: { nodes: [{ isResolved: true }, { isResolved: false }] },
  commits: { nodes: [{ commit: { statusCheckRollup: { state: "SUCCESS" } } }] },
  ...o,
});

/** A fake gh: answers each items query from `world`, counting calls and the numbers asked. */
function fake(world: Record<number, JsonObject>, o: { remaining?: number; fail?: string } = {}) {
  const calls: string[][] = [];

  const run: GhRun = async (args) => {
    calls.push(args);

    if (o.fail) return { stdout: "", stderr: o.fail, code: 1 };
    const query = args.find((a) => a.startsWith("query=")) ?? "";
    const repo: JsonObject = {};

    for (const m of query.matchAll(/i(\d+):issueOrPullRequest/g)) repo["i" + m[1]] = world[Number(m[1])] ?? null;

    return { stdout: JSON.stringify({ data: { rateLimit: { cost: 1, remaining: o.remaining ?? 4000, resetAt: "2099-01-01T00:00:00Z" }, repository: repo } }), stderr: "", code: 0 };
  };

  return { run, calls };
}

const clock = () => {
  const c = { t: 1_000_000 };

  return { c, now: () => c.t };
};

const make = (world: Record<number, JsonObject>, extra: Partial<ConstructorParameters<typeof GhBulk>[0]> & { remaining?: number } = {}) => {
  const f = fake(world, { remaining: extra.remaining });
  const k = clock();
  const bulk = new GhBulk({ run: f.run, now: k.now, sleep: async () => undefined, ...extra });

  return { bulk, ...f, ...k };
};

describe("query and parse", () => {
  test("one query holds every number, mixed issues and PRs", () => {
    const q = buildItemsQuery([2818, 2819, 2249]);

    expect(q.match(/issueOrPullRequest/g)?.length).toBe(3);
    expect(q).toContain("i2818:issueOrPullRequest(number:2818)");
    expect(q).toContain("fragment I on Issue");
    expect(q).toContain("fragment P on PullRequest");
    expect(q).toContain("rateLimit{cost remaining resetAt}");
  });

  test("heads query rejects a branch a GraphQL string cannot carry", () => {
    expect(buildHeadsQuery(["feat/x"], ["OPEN"], 5)).toContain('headRefName:"feat/x"');
    expect(() => buildHeadsQuery(['x"){evil'], [], 5)).toThrow("branch name");
    // GitHub rejects a fragment nothing selects
    expect(buildHeadsQuery(["feat/x"], ["OPEN"], 5)).not.toContain("fragment I ");
  });

  test("every fragment a query defines is spread (GitHub rejects unused ones)", () => {
    const queries = {
      items: buildItemsQuery([1, 2]),
      heads: buildHeadsQuery(["feat/x"], ["OPEN"], 5),
      search: buildSearchQuery(10),
    };

    for (const [name, q] of Object.entries(queries)) {
      const defined = [...q.matchAll(/fragment (\w+) on /g)].map((m) => m[1]);

      expect(defined.length, name).toBeGreaterThan(0);

      for (const [, s] of q.matchAll(/\.\.\.(\w+)/g)) expect(defined, name + " defines " + s).toContain(s);

      for (const f of defined) expect(new RegExp("\\.\\.\\." + f + "\\b").test(q), name + " spreads " + f).toBe(true);
    }
  });

  test("maps an issue and a PR, a null alias is missing", () => {
    const out = JSON.stringify({ data: { repository: { i1: issueNode(1, "CLOSED"), i2: prNode(2), i3: null } } });
    const { value } = parseItems(out, REPO, [1, 2, 3]);

    expect(value[1]).toMatchObject({ kind: "issue", state: "CLOSED", labels: ["bug"], closedBy: [{ number: 901, state: "MERGED" }] });
    expect(value[2]).toMatchObject({ kind: "pr", checks: "SUCCESS", unresolved: 1, closes: [1], mergeable: "MERGEABLE", head: "b2" });
    expect(value[3]).toBeNull();
  });

  test("an error on an alias other than NOT_FOUND fails the call, so a fault is not cached as missing", () => {
    const body = (type: string) => JSON.stringify({ data: { repository: { i1: null } }, errors: [{ type, path: ["repository", "i1"], message: "boom" }] });

    expect(parseItems(body("NOT_FOUND"), REPO, [1]).value[1]).toBeNull();
    expect(() => parseItems(body("INTERNAL"), REPO, [1])).toThrow("boom");
  });

  test("lines: closed issue shows its date, an open PR its live state", () => {
    expect(itemLine(mapItem(issueNode(7, "CLOSED"), REPO)!)).toBe('#7 issue CLOSED 2026-01-02 "issue 7" [bug] https://x/7');
    expect(itemLine(mapItem(prNode(8), REPO)!)).toContain("checks:SUCCESS merge:MERGEABLE/CLEAN review:NONE threads:1");
    expect(linkedLines([mapItem(issueNode(7), REPO)!, mapItem(prNode(8), REPO)!, null], [7, 8, 9])).toEqual(["#7 issue closed by #907 MERGED", "#8 pr closes #1", "#9 not found"]);
    expect(ageText(30_000)).toBe("30s");
    expect(ageText(10 * 60_000)).toBe("10m");
    expect(ageText(3 * 3600_000)).toBe("3h");
  });
});

describe("batching", () => {
  test("a batch of N is one request", async () => {
    const world = Object.fromEntries(Array.from({ length: 12 }, (_, i) => [2818 + i, i % 2 ? prNode(2818 + i) : issueNode(2818 + i)]));
    const { bulk, calls } = make(world);
    const nums = Object.keys(world).map(Number);
    const r = await bulk.read(REPO, nums, { need: Need.Meta });

    expect(calls.length).toBe(1);
    expect(Object.keys(r.items).length).toBe(12);
    expect(r.items[2818]!.source).toBe("live");
    expect(r.error).toBeUndefined();
  });

  test("concurrent reads inside the window share one request", async () => {
    const world = { 1: issueNode(1), 2: issueNode(2), 3: prNode(3) };
    const f = fake(world);
    const bulk = new GhBulk({ run: f.run, windowMs: 20 });
    await Promise.all([bulk.read(REPO, [1], { need: Need.Meta }), bulk.read(REPO, [2], { need: Need.Meta }), bulk.read(REPO, [3], { need: Need.Meta })]);

    expect(f.calls.length).toBe(1);
    expect(f.calls[0]!.find((a) => a.startsWith("query="))).toContain("i3:");
  });

  test("more numbers than a page are paged", async () => {
    const world = Object.fromEntries(Array.from({ length: 85 }, (_, i) => [i + 1, issueNode(i + 1)]));
    const { bulk, calls } = make(world);
    await bulk.read(REPO, Object.keys(world).map(Number), { need: Need.Meta });

    expect(calls.length).toBe(3);
  });
});

describe("cache", () => {
  test("a repeat inside the TTL is a hit with its age", async () => {
    const { bulk, calls, c } = make({ 1: issueNode(1) });
    await bulk.read(REPO, [1], { need: Need.Meta });
    c.t += 90_000;
    const r = await bulk.read(REPO, [1], { need: Need.Meta });

    expect(calls.length).toBe(1);
    expect(r.items[1]).toMatchObject({ source: "cache", ageMs: 90_000 });
    expect(bulk.stats().hits).toBe(1);
  });

  test("only the misses of a mixed request are read", async () => {
    const { bulk, calls } = make({ 1: issueNode(1), 2: issueNode(2) });
    await bulk.read(REPO, [1], { need: Need.Meta });
    await bulk.read(REPO, [1, 2], { need: Need.Meta });

    expect(calls.length).toBe(2);
    expect(calls[1]!.find((a) => a.startsWith("query="))).not.toContain("i1:");
  });

  test("meta past its TTL is served stale and refreshed in the background", async () => {
    const { bulk, calls, c } = make({ 1: issueNode(1) });
    await bulk.read(REPO, [1], { need: Need.Meta });
    c.t += defaultPolicy().metaTtlMs + 1000;
    const r = await bulk.read(REPO, [1], { need: Need.Meta });

    expect(r.items[1]!.source).toBe("stale");
    await Bun.sleep(5);
    expect(calls.length).toBe(2);
    expect(bulk.peek(REPO, 1)!.at).toBe(c.t);
  });

  test("meta past TTL plus the stale window is a blocking read", async () => {
    const p = defaultPolicy();
    const { bulk, calls, c } = make({ 1: issueNode(1) });
    await bulk.read(REPO, [1], { need: Need.Meta });
    c.t += p.metaTtlMs + p.metaStaleMs + 1;
    const r = await bulk.read(REPO, [1], { need: Need.Meta });

    expect(r.items[1]!.source).toBe("live");
    expect(calls.length).toBe(2);
  });

  test("live PR state is never served stale: past its short TTL it is read", async () => {
    const world = { 5: prNode(5, { commits: { nodes: [{ commit: { statusCheckRollup: { state: "PENDING" } } }] } }) };
    const { bulk, calls, c } = make(world);
    await bulk.read(REPO, [5], { need: Need.State });
    c.t += 10_000;
    expect((await bulk.read(REPO, [5], { need: Need.State })).items[5]!.source).toBe("cache");
    c.t += 15_000;
    expect((await bulk.read(REPO, [5], { need: Need.State })).items[5]!.source).toBe("live");
    expect(calls.length).toBe(2);
  });

  test("a settled PR's state keeps longer than a moving one's", () => {
    const p = defaultPolicy();
    const settled: Held = { item: mapItem(prNode(1), REPO)!, at: 0 };
    const moving: Held = { item: mapItem(prNode(1, { mergeable: "UNKNOWN" }), REPO)!, at: 0 };

    expect(ttlOf(settled, Need.State, p)).toBe(p.stateSettledTtlMs);
    expect(ttlOf(moving, Need.State, p)).toBe(p.stateTtlMs);
    expect(ttlOf(settled, Need.Meta, p)).toBe(p.metaTtlMs);
  });

  test("a merged PR, a closed issue and a closed PR are cached indefinitely", async () => {
    const world = { 1: prNode(1, { state: "MERGED" }), 2: issueNode(2, "CLOSED"), 3: prNode(3, { state: "CLOSED" }) };
    const { bulk, calls, c } = make(world);
    await bulk.read(REPO, [1, 2, 3], { need: Need.State });
    c.t += 365 * 86400_000;
    const r = await bulk.read(REPO, [1, 2, 3], { need: Need.State });

    expect(calls.length).toBe(1);
    expect(Object.values(r.items).every((x) => x.source === "cache")).toBe(true);
    expect(isImmutable(mapItem(prNode(1, { state: "MERGED" }), REPO)!)).toBe(true);
  });

  test("immutable-ttl bounds an immutable entry when configured", async () => {
    const { bulk, calls, c } = make({ 1: prNode(1, { state: "MERGED" }) }, { policy: { immutableTtlMs: 1000 } });
    await bulk.read(REPO, [1], { need: Need.Meta });
    c.t += 5000;
    await bulk.read(REPO, [1], { need: Need.Meta });

    expect(calls.length).toBe(2);
  });

});

describe("cache invalidation and seeding", () => {
  test("a missing number is remembered for a short while, then asked again", async () => {
    const { bulk, calls, c } = make({});
    expect((await bulk.read(REPO, [9], { need: Need.Meta })).items[9]!.item).toBeNull();
    await bulk.read(REPO, [9], { need: Need.Meta });
    expect(calls.length).toBe(1);
    c.t += 61_000;
    await bulk.read(REPO, [9], { need: Need.Meta });
    expect(calls.length).toBe(2);
  });

  test("fresh bypasses every TTL, even an immutable entry", async () => {
    const { bulk, calls } = make({ 1: prNode(1, { state: "MERGED" }) });
    await bulk.read(REPO, [1], { need: Need.Meta });
    const r = await bulk.read(REPO, [1], { need: Need.Meta, fresh: true });

    expect(calls.length).toBe(2);
    expect(r.items[1]!.source).toBe("live");
  });

  test("a local head that GitHub has not seen makes the entry stale", async () => {
    const { bulk, calls } = make({ 5: prNode(5) });
    await bulk.read(REPO, [5], { need: Need.State });
    await bulk.read(REPO, [5], { need: Need.State, heads: { 5: "a".repeat(40) } });
    expect(calls.length).toBe(1);
    await bulk.read(REPO, [5], { need: Need.State, heads: { 5: "b".repeat(40) } });
    expect(calls.length).toBe(2);
  });

  test("an entry that lacks the body cannot answer a read that wants it", async () => {
    const { bulk, calls } = make({ 5: prNode(5) });
    const view: PrView = { title: "t", state: "OPEN", url: "u", headRefOid: "c".repeat(40), mergeable: "MERGEABLE", statusCheckRollup: [{ name: "a", status: "COMPLETED", conclusion: "SUCCESS" }], labels: [] };
    bulk.seed(REPO, 5, view);
    expect((await bulk.read(REPO, [5], { need: Need.State })).items[5]!.source).toBe("cache");
    expect(calls.length).toBe(0);
    await bulk.read(REPO, [5], { need: Need.Meta, links: true });
    expect(calls.length).toBe(1);
  });

  test("seeding from the claimed-PR batch makes pr-state a hit with no call", async () => {
    const { bulk, calls } = make({});
    bulk.seed(REPO, 7, { title: "t", state: "OPEN", url: "u", headRefOid: "d".repeat(40), mergeable: "MERGEABLE", mergeStateStatus: "CLEAN", statusCheckRollup: [{ name: "a", status: "IN_PROGRESS" }], labels: [], humanUnresolved: 2, botUnresolved: 1 });
    const r = await bulk.read(REPO, [7], { need: Need.State });

    expect(calls.length).toBe(0);
    expect(r.items[7]!.item).toMatchObject({ checks: "PENDING", unresolved: 3, mergeable: "MERGEABLE" });
  });

  test("a write drops the named items; with none it marks open PR state stale but keeps meta", async () => {
    const { bulk, calls } = make({ 1: issueNode(1), 5: prNode(5) });
    await bulk.read(REPO, [1, 5], { need: Need.Meta });
    expect(bulk.invalidate(REPO)).toBe(1);
    expect((await bulk.read(REPO, [5], { need: Need.Meta })).items[5]!.source).toBe("cache");
    expect((await bulk.read(REPO, [5], { need: Need.State })).items[5]!.source).toBe("live");
    expect(bulk.invalidate(REPO, [1])).toBe(1);
    await bulk.read(REPO, [1], { need: Need.Meta });
    expect(calls.length).toBe(3);
  });

  test("entries are capped, evicting a mutable one before an immutable one", async () => {
    const { bulk } = make({ 1: prNode(1, { state: "MERGED" }), 2: issueNode(2), 3: issueNode(3) }, { policy: { maxEntries: 2 } });
    await bulk.read(REPO, [1, 2, 3], { need: Need.Meta });

    expect(bulk.peek(REPO, 1)).toBeDefined();
    expect(bulk.stats().entries).toBe(2);
  });
});

describe("rate limit", () => {
  test("paused: held items are served with the reason, a miss gets no call", async () => {
    let pause: string | undefined;
    const { bulk, calls, c } = make({ 1: issueNode(1), 2: issueNode(2) }, { paused: () => pause });
    await bulk.read(REPO, [1], { need: Need.Meta });
    c.t += 5 * 3600_000;
    pause = "GitHub rate limit reached";
    const r = await bulk.read(REPO, [1, 2], { need: Need.Meta });

    expect(r.items[1]!.source).toBe("stale");
    expect(r.items[2]).toBeUndefined();
    expect(r.error).toBe("GitHub rate limit reached");
    expect(calls.length).toBe(1);
  });

  test("fresh goes through a pause: the caller asked for a live read", async () => {
    const { bulk, calls } = make({ 1: issueNode(1) }, { paused: () => "limited" });
    await bulk.read(REPO, [1], { need: Need.Meta, fresh: true });

    expect(calls.length).toBe(1);
  });

  test("few points left: only misses are read, held entries are served stale until the reset", async () => {
    const { bulk, calls, c } = make({ 1: issueNode(1), 2: issueNode(2) }, { remaining: 50 });
    await bulk.read(REPO, [1], { need: Need.Meta });
    expect(bulk.stats().remaining).toBe(50);
    c.t += 5 * 3600_000;
    const r = await bulk.read(REPO, [1, 2], { need: Need.State });

    expect(r.items[1]!.source).toBe("stale");
    expect(r.items[2]!.source).toBe("live");
    expect(r.error).toContain("rate limit nearly spent");
    expect(calls.length).toBe(2);
    expect(calls[1]!.find((a) => a.startsWith("query="))).not.toContain("i1:");
  });

  test("a failed call reaches the gate and an earlier reply still serves", async () => {
    const seen: string[] = [];
    const k = clock();
    let fail = false;

    const run: GhRun = async () =>
      fail ? { stdout: "", stderr: "API rate limit exceeded", code: 1 } : { stdout: JSON.stringify({ data: { repository: { i1: issueNode(1) } } }), stderr: "", code: 0 };

    const bulk = new GhBulk({ run, now: k.now, sleep: async () => undefined, onLimited: (t) => seen.push(t) });
    await bulk.read(REPO, [1], { need: Need.Meta });
    fail = true;
    const r = await bulk.read(REPO, [1], { need: Need.Meta, fresh: true });

    expect(seen.join(" ")).toContain("rate limit");
    expect(r.error).toBeDefined();
    expect(r.items[1]!.item!.number).toBe(1);
  });

  test("points are counted from the reply", async () => {
    const { bulk } = make({ 1: issueNode(1) });
    await bulk.read(REPO, [1], { need: Need.Meta });

    expect(bulk.stats()).toMatchObject({ calls: 1, points: 1, misses: 1 });
  });
});

describe("lists", () => {
  test("a repeated search is served from the cache with its age, fresh re-runs it", async () => {
    let n = 0;
    const k = clock();

    const run: GhRun = async () => {
      n++;

      return { stdout: JSON.stringify({ data: { search: { issueCount: 1, nodes: [issueNode(4)] } } }), stderr: "", code: 0 };
    };

    const bulk = new GhBulk({ run, now: k.now });
    const req = { op: "search" as const, query: "repo:o/r is:pr x", limit: 10 };
    const a = await runGhRequest(bulk, req);
    k.c.t += 30_000;
    const b = await runGhRequest(bulk, req);

    expect(n).toBe(1);
    expect(a.list!.length).toBe(1);
    expect(b.ageMs).toBe(30_000);
    await runGhRequest(bulk, { ...req, fresh: true });
    expect(n).toBe(2);
  });

  test("what a list returns warms single reads", async () => {
    const k = clock();
    let n = 0;

    const run: GhRun = async () => {
      n++;

      return { stdout: JSON.stringify({ data: { repository: { h0: { nodes: [prNode(11)] } } } }), stderr: "", code: 0 };
    };

    const bulk = new GhBulk({ run, now: k.now });
    const got = await runGhRequest(bulk, { op: "heads", repo: REPO, heads: ["b11"], state: "open", limit: 5 });

    expect(got.byHead!.b11![0]!.number).toBe(11);
    expect((await runGhRequest(bulk, { op: "items", repo: REPO, numbers: [11], need: Need.Meta })).items![11]!.source).toBe("cache");
    expect(n).toBe(1);
  });

  test("a request the server should not run is refused", () => {
    expect(requestProblem({ op: "items", repo: "bad", numbers: [1], need: Need.Meta })).toContain("owner/name");
    expect(requestProblem({ op: "items", repo: REPO, numbers: [], need: Need.Meta })).toContain("numbers");
    expect(requestProblem({ op: "items", repo: REPO, numbers: [1.5], need: Need.Meta })).toContain("numbers");
    expect(requestProblem({ op: "heads", repo: REPO, heads: ["a"], state: "weird", limit: 1 })).toContain("state");
    expect(requestProblem({ op: "search", query: " ", limit: 1 })).toContain("query");
    expect(requestProblem({ op: "items", repo: REPO, numbers: [1, 2], need: Need.State })).toBeUndefined();
  });
});
