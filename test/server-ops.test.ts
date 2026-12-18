import { describe, expect, test } from "bun:test";
import { PrBatcher } from "../src/pr-batch";
import { budgetOf, DEFAULT_PAUSE_MS, ghResetLookup, isRateLimited, MAX_PAUSE_MS, MIN_PAUSE_MS, RateBudget, RateGate } from "../src/rate-limit";
import { Cache } from "../src/server-cache";
import { formatStatus, keyRows, type ServerStatus } from "../src/server-cmd";

const settle = async () => {
  for (let i = 0; i < 5; i++) await Promise.resolve();
};

describe("rate limit gate", () => {
  test("recognises what gh and GraphQL print for a limit", () => {
    for (const t of ["gh: API rate limit exceeded for user ID 1 (HTTP 403)", "You have exceeded a secondary rate limit", `{"errors":[{"type":"RATE_LIMITED"}]}`]) expect(isRateLimited(t)).toBe(true);

    for (const t of ["could not resolve to a PullRequest", "rateLimit{cost remaining}", "timed out"]) expect(isRateLimited(t)).toBe(false);
  });

  test("a limit pauses gh until the default, then until the reset GitHub reports", async () => {
    let t = 1_000_000;
    const gate = new RateGate({ now: () => t, lookupReset: async () => t + 20 * 60_000 });
    expect(gate.message()).toBeUndefined();
    expect(gate.observe("gh: API rate limit exceeded")).toBe(true);
    expect(gate.message()).toContain("gh calls paused until");
    expect(gate.stats()).toMatchObject({ paused: true, trips: 1, untilMs: t + DEFAULT_PAUSE_MS });
    await settle();
    expect(gate.stats().untilMs).toBe(t + 20 * 60_000);
    t += 20 * 60_000 - 1;
    expect(gate.message()).toBeDefined();
    t += 1;
    expect(gate.message()).toBeUndefined();
    expect(gate.stats().paused).toBe(false);
  });

  test("a forced refresh is let through once per pause, and always outside one", () => {
    let t = 0;
    const gate = new RateGate({ now: () => t });
    expect(gate.allowForced()).toBe(true);
    expect(gate.allowForced()).toBe(true);
    gate.observe("API rate limit exceeded");
    expect(gate.allowForced()).toBe(true);
    expect(gate.allowForced()).toBe(false);
    expect(gate.allowForced()).toBe(false);
    t += DEFAULT_PAUSE_MS;
    expect(gate.allowForced()).toBe(true);
    gate.observe("API rate limit exceeded");
    expect(gate.allowForced()).toBe(true);
    expect(gate.allowForced()).toBe(false);
  });
});

describe("rate limit gate, reset lookup", () => {
  test("a reset that is too near is stretched, one too far is cut, an unreadable one keeps the default", async () => {
    const at = async (reset: number | undefined) => {
      const gate = new RateGate({ now: () => 0, lookupReset: async () => reset });
      gate.observe("rate limit exceeded");
      await settle();

      return gate.stats().untilMs;
    };

    expect(await at(1_000)).toBe(MIN_PAUSE_MS);
    expect(await at(10 * 3_600_000)).toBe(MAX_PAUSE_MS);
    expect(await at(undefined)).toBe(DEFAULT_PAUSE_MS);
  });

  describe("reset lookup", () => {
    const GRAPHQL_RESET = "2026-11-17T05:00:00Z";
    const CORE_RESET_SECONDS = 1763355600;

    /** A `gh` that answers the GraphQL `rateLimit` read with `graphql` and the REST `rate_limit` read with `rest`. */
    const fakeGh = (graphql: string, rest: string) => {
      const calls: string[][] = [];

      const gh = async (args: string[]) => {
        calls.push(args);

        return args[1] === "graphql" ? graphql : rest;
      };

      return { gh, calls };
    };

    test("a used-up GraphQL budget pauses until the reset GraphQL's own rateLimit field reports", async () => {
      const { gh, calls } = fakeGh(`0 ${GRAPHQL_RESET}`, "");
      expect(await ghResetLookup(gh)).toBe(Date.parse(GRAPHQL_RESET));
      expect(calls.find((c) => c[1] === "graphql")).toContain("query=query{rateLimit{remaining resetAt}}");
    });

    test("GraphQL points left mean the reset comes from the used-up REST resources", async () => {
      expect(await ghResetLookup(fakeGh(`4000 ${GRAPHQL_RESET}`, String(CORE_RESET_SECONDS)).gh)).toBe(CORE_RESET_SECONDS * 1000);
    });

    test.each([
      ["REST", 600, CORE_RESET_SECONDS * 1000],
      ["GraphQL", -600, (CORE_RESET_SECONDS - 600) * 1000],
    ])("both budgets used up: the earlier reset (%s) wins", async (_, graphqlOffsetSeconds, expected) => {
      const graphqlAt = new Date((CORE_RESET_SECONDS + graphqlOffsetSeconds) * 1000).toISOString();
      expect(await ghResetLookup(fakeGh(`0 ${graphqlAt}`, String(CORE_RESET_SECONDS)).gh)).toBe(expected);
    });

    test("the REST read leaves out its own graphql resource, which can disagree with GraphQL", async () => {
      const { gh, calls } = fakeGh("", "");
      await ghResetLookup(gh);
      expect(calls.find((c) => c[1] === "rate_limit")?.at(-1)).toContain('.key != "graphql"');
    });

    test("nothing readable keeps the default pause", async () => {
      expect(await ghResetLookup(fakeGh("", "").gh)).toBeUndefined();
      expect(await ghResetLookup(fakeGh("null null", "0").gh)).toBeUndefined();
    });
  });
});

describe("rate limit gate, scopes", () => {
  test("another failure during a pause does not count as a new trip", () => {
    const gate = new RateGate({ now: () => 0 });
    gate.observe("API rate limit exceeded");
    gate.observe("API rate limit exceeded");
    expect(gate.stats().trips).toBe(1);
  });

  test("a primary GraphQL limit leaves REST open; a REST, secondary or unknown limit pauses it too", () => {
    const rest = (text: string, budget?: RateBudget) => {
      const gate = new RateGate({ now: () => 0 });
      gate.observe(text, budget);

      return gate.restMessage();
    };

    expect(rest("API rate limit exceeded", RateBudget.GraphQl)).toBeUndefined();
    expect(rest("API rate limit exceeded", RateBudget.Core)).toContain("gh calls paused until");
    expect(rest("You have exceeded a secondary rate limit", RateBudget.GraphQl)).toContain("gh calls paused until");
    expect(rest("API rate limit exceeded")).toContain("gh calls paused until");
  });

  test("a REST limit during a GraphQL pause closes REST too, and the next pause starts afresh", () => {
    let t = 0;
    const gate = new RateGate({ now: () => t });
    gate.observe("API rate limit exceeded", RateBudget.GraphQl);
    expect(gate.restMessage()).toBeUndefined();
    gate.observe("API rate limit exceeded", RateBudget.Core);
    expect(gate.restMessage()).toBeDefined();
    t += DEFAULT_PAUSE_MS;
    expect(gate.restMessage()).toBeUndefined();
    gate.observe("API rate limit exceeded", RateBudget.GraphQl);
    expect(gate.restMessage()).toBeUndefined();
  });

  test.each([
    [["gh", "api", "graphql", "-f", "query=x"], RateBudget.GraphQl],
    [["gh", "pr", "view", "3"], RateBudget.GraphQl],
    [["gh", "api", "repos/{owner}/{repo}/pulls/3"], RateBudget.Core],
    [["gh", "api", "rate_limit"], RateBudget.Unknown],
    [["sh", "-c", "gh pr view"], RateBudget.Unknown],
  ])("%p spends the %p budget", (cmd, budget) => {
    expect(budgetOf(cmd)).toBe(budget);
  });

  test("a failure that is not a limit changes nothing", () => {
    const gate = new RateGate();
    expect(gate.observe("network is unreachable")).toBe(false);
    expect(gate.message()).toBeUndefined();
  });

});

describe("rate limit gate, simulated reply", () => {
  test("simulated rate-limit reply: the batcher stops calling gh until the reset and serves its last reply", async () => {
    let t = 0;
    let calls = 0;
    let limited = false;
    const gate = new RateGate({ now: () => t });
    const pr = { number: 1, url: "u", title: "t", isDraft: false, updatedAt: "2026-01-01T00:00:00Z", state: "OPEN", headRefOid: "a", mergeable: "MERGEABLE", mergeStateStatus: "CLEAN", commits: { nodes: [{ commit: { statusCheckRollup: { contexts: { nodes: [{ __typename: "CheckRun", name: "ci", status: "IN_PROGRESS" }] } } } }] }, reviewRequests: { nodes: [] }, latestReviews: { nodes: [] }, comments: { nodes: [] }, reviewThreads: { nodes: [] } };
    const reply = JSON.stringify({ data: { rateLimit: { cost: 1 }, repository: { p1: pr } } });

    const batcher = new PrBatcher({
      now: () => t,
      sleep: async () => undefined,
      paused: () => gate.message(),
      onError: (_k, e) => gate.observe(e.message),
      run: async () => {
        calls++;

        return limited ? { stdout: "", stderr: "gh: API rate limit exceeded for user ID 1 (HTTP 403)", code: 1 } : { stdout: reply, stderr: "", code: 0 };
      },
    });

    const first = await batcher.get("o/r", [1], { force: true });
    expect(first.prs[1]).toBeTruthy();
    expect(calls).toBe(1);

    limited = true;
    t += 61_000;
    const hit = await batcher.get("o/r", [1]);
    expect(calls).toBe(2);
    expect(hit.error).toContain("rate limit");
    expect(hit.prs[1]).toBeTruthy();
    expect(gate.message()).toContain("paused");

    // paused: more refreshes make no gh call, serve the last reply and name the pause. The pause is no failure, so it leaves no backoff
    t += 5_000;

    for (let i = 0; i < 3; i++) {
      const got = await batcher.get("o/r", [1]);
      expect(got.error).toContain("GitHub rate limit reached");
      expect(got.prs[1]).toBeTruthy();
    }

    expect(calls).toBe(2);
    expect(batcher.stats().cache.keys["gh:prs:o/r"]!.failures).toBe(1);

    // past the reset gh is called again
    limited = false;
    t += DEFAULT_PAUSE_MS + 1;
    t += 60_000;
    const after = await batcher.get("o/r", [1]);
    expect(calls).toBe(3);
    expect(after.error).toBeUndefined();
  });

  test("a forced read (the user's r) goes past the pause", async () => {
    let calls = 0;
    const gate = new RateGate({ now: () => 0 });
    gate.observe("API rate limit exceeded");
    const batcher = new PrBatcher({ sleep: async () => undefined, paused: () => gate.message(), run: async () => (calls++, { stdout: "", stderr: "boom", code: 1 }) });
    await expect(batcher.get("o/r", [1])).rejects.toThrow("GitHub rate limit reached");
    expect(calls).toBe(0);
    await expect(batcher.get("o/r", [1], { force: true })).rejects.toThrow();
    expect(calls).toBe(1);
  });
});

describe("per-key counters", () => {
  test("hits, misses, in flight and the last error are kept per key", async () => {
    const t = 0;
    const cache = new Cache<number>({ now: () => t, backoffBaseMs: 1 });
    const opts = { ttlMs: 100, staleMs: 1000 };
    await cache.get("a", async () => 1, opts);
    await cache.get("a", async () => 1, opts);
    await cache.get("a", async () => 1, opts);
    await cache
      .get(
        "b",
        async () => {
          throw new Error("boom");
        },
        opts,
      )
      .catch(() => undefined);
    let release = () => {};
    const slow = cache.get("b", () => new Promise<number>((r) => (release = () => r(2))), { ...opts, force: true });
    await settle();
    expect(cache.stats().keys.b).toMatchObject({ inFlight: true, lastError: "boom", lastErrorAtMs: 0, failures: 1 });
    release();
    await slow;
    expect(cache.stats().keys.a).toMatchObject({ hits: 2, misses: 1, inFlight: false });
    // the last error outlives the success that cleared `error`
    expect(cache.stats().keys.b).toMatchObject({ misses: 2, inFlight: false, lastError: "boom", failures: 0 });
    expect(cache.stats().keys.b!.error).toBeUndefined();
  });
});

describe("server status", () => {
  const status: ServerStatus = {
    version: "abc",
    pid: 42,
    uptimeMs: 3_725_000,
    subscribers: 2,
    hits: 5,
    misses: 3,
    shared: 1,
    fetches: 3,
    inFlight: 1,
    queued: 0,
    keys: { "top:w1": { hits: 4, misses: 2, inFlight: true, atMs: 90_000 } },
    perf: { keys: { perf: { hits: 1, misses: 1, inFlight: false } } },
    prBatch: { calls: 2, prs: 8, points: 9, cache: { keys: { "gh:prs:o/r": { hits: 0, misses: 2, inFlight: false, lastError: "boom", lastErrorAtMs: 80_000 } } } },
    sweep: { runs: 3, lastAt: 60_000 },
    rateLimit: { paused: true, message: "GitHub rate limit reached: gh calls paused until 14:32:10, showing cached data" },
  };

  test("prints uptime, the rate-limit pause and every key's counters", () => {
    const text = formatStatus(status, 100_000);
    expect(text).toContain("up 1h 2m");
    expect(text).toContain("subscribers 2");
    expect(text).toContain("gh: GitHub rate limit reached");
    expect(text).toMatch(/top:w1 +hits 4 +misses 2 +in flight/);
    expect(text).toContain("last error 20s ago: boom");
    expect(text).toContain("pr batch: 2 calls, 8 PRs, 9 points");
  });

  test("keys from every cache are listed once, sorted", () => {
    expect(keyRows(status).map(([k]) => k)).toEqual(["gh:prs:o/r", "perf", "top:w1"]);
  });

});
