import { describe, expect, test } from "bun:test";
import { PrBatcher } from "../src/pr-batch";
import { isRateLimited } from "../src/rate-limit";
import { Cache } from "../src/server-cache";

const PAUSE_MS = 5 * 60_000;

/** The pause a limited reply starts, as the server's gate sets it: `message` while it lasts, `observe` on a failure's text. */
function pauseOnLimit(now: () => number) {
  let until = 0;

  return {
    message: () => (now() < until ? "GitHub rate limit reached: gh calls paused, showing cached data" : undefined),
    observe: (text: string) => {
      if (isRateLimited(text) && now() >= until) until = now() + PAUSE_MS;
    },
  };
}

const settle = async () => {
  for (let i = 0; i < 5; i++) await Promise.resolve();
};

describe("rate limit gate", () => {
  test("recognises what gh and GraphQL print for a limit", () => {
    for (const t of ["gh: API rate limit exceeded for user ID 1 (HTTP 403)", "You have exceeded a secondary rate limit", `{"errors":[{"type":"RATE_LIMITED"}]}`]) expect(isRateLimited(t)).toBe(true);

    for (const t of ["could not resolve to a PullRequest", "rateLimit{cost remaining}", "timed out"]) expect(isRateLimited(t)).toBe(false);
  });
});

describe("rate limit gate, simulated reply", () => {
  test("simulated rate-limit reply: the batcher stops calling gh until the reset and serves its last reply", async () => {
    let t = 0;
    let calls = 0;
    let limited = false;
    const gate = pauseOnLimit(() => t);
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
    t += PAUSE_MS + 1;
    t += 60_000;
    const after = await batcher.get("o/r", [1]);
    expect(calls).toBe(3);
    expect(after.error).toBeUndefined();
  });

  test("a forced read (the user's r) goes past the pause", async () => {
    let calls = 0;
    const gate = pauseOnLimit(() => 0);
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
