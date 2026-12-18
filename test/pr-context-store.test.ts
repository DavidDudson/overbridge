import { describe, expect, test } from "bun:test";
import type { LogsReply, LogsRequest } from "../src/ci-logs";
import type { Parsed } from "../src/gh-bulk";
import { CONTEXT_VERSION, type ContextProbe, type PrContext, type RawContext, UNPROBED_TTL_MS } from "../src/pr-context";
import { type ContextDeps, MAX_LOGS, PrContextStore } from "../src/pr-context-store";

const SHA_A = "a".repeat(40);
const SHA_B = "b".repeat(40);

const raw = (over: Partial<RawContext> = {}): RawContext => ({
  v: CONTEXT_VERSION,
  slug: "o/r",
  pr: 7,
  title: "t",
  state: "OPEN",
  url: "u",
  headSha: SHA_A,
  baseRef: "main",
  baseSha: SHA_B,
  mergeable: "MERGEABLE",
  mergeStateStatus: "BLOCKED",
  checks: "FAILURE",
  updatedAt: "2026-01-01T00:00:00Z",
  threads: [],
  reviews: [],
  requested: [],
  truncated: [],
  rows: [{ name: "build", state: "FAILURE", bucket: "fail", link: "https://github.com/o/r/actions/runs/1/job/2" }],
  ...over,
});

interface Rig {
  deps: ContextDeps;
  now: { t: number };
  files: Map<string, PrContext>;
  calls: { graphql: number; logs: LogsRequest[] };
  reply: { raw: RawContext; probe: ContextProbe | undefined; paused: string | undefined; fail: string | undefined; logs: LogsReply };
}

function rig(): Rig {
  const now = { t: 1_000_000 };
  const files = new Map<string, PrContext>();
  const logs: LogsRequest[] = [];
  const calls = { graphql: 0, logs };
  const reply: Rig["reply"] = { raw: raw(), probe: undefined, paused: undefined, fail: undefined, logs: { ok: true, sections: [{ job: "Build", step: "Test", lines: ["boom"], total: 1 }], cached: false, live: false } };

  const deps: ContextDeps = {
    graphql: async () => {
      calls.graphql++;

      if (reply.fail) throw new Error(reply.fail);
      const parsed: Parsed<RawContext> = { value: reply.raw };

      return parsed;
    },
    probe: () => reply.probe,
    logs: async (req) => {
      calls.logs.push(req);

      return reply.logs;
    },
    git: () => undefined,
    read: (slug, pr) => files.get(slug + "#" + pr),
    write: (b) => void files.set(b.slug + "#" + b.pr, b),
    list: (slug) => [...files.values()].flatMap((b) => (b.slug === slug ? [b.pr] : [])),
    paused: () => reply.paused,
    now: () => now.t,
  };

  return { deps, now, files, calls, reply };
}

describe("PrContextStore", () => {
  test("the first read builds and writes the bundle with a log tail and no git clone noted", async () => {
    const r = rig();
    const out = await new PrContextStore(r.deps).get("o/r", 7, false);

    expect(out.ok && out.ageMs).toBe(0);
    const b = out.ok ? out.bundle : undefined;
    expect(b?.failing).toEqual([{ name: "build", state: "FAILURE", link: "https://github.com/o/r/actions/runs/1/job/2", logTail: expect.stringContaining("boom") }]);
    expect(b?.conflict).toMatchObject({ known: false });
    // `pr status` groups checks from these rows, and matches a failing one to its log by link
    expect(b?.rows).toEqual([{ name: "build", bucket: "fail", link: "https://github.com/o/r/actions/runs/1/job/2" }]);
    expect(r.calls.logs).toEqual([{ slug: "o/r", job: "2" }]);
    expect(r.files.has("o/r#7")).toBe(true);
  });

  test("a later read inside the window is served with its age and calls nothing", async () => {
    const r = rig();
    const s = new PrContextStore(r.deps);
    await s.get("o/r", 7, false);
    r.now.t += 30_000;
    const out = await s.get("o/r", 7, false);

    expect(out).toMatchObject({ ok: true, ageMs: 30_000 });
    expect(r.calls.graphql).toBe(1);
  });

  test("fresh reads again whatever the age", async () => {
    const r = rig();
    const s = new PrContextStore(r.deps);
    await s.get("o/r", 7, false);
    await s.get("o/r", 7, true);

    expect(r.calls.graphql).toBe(2);
  });

  test("past the window a store that looked since and sees a new head makes it read again; one that agrees does not", async () => {
    const r = rig();
    const s = new PrContextStore(r.deps);
    await s.get("o/r", 7, false);
    r.now.t += UNPROBED_TTL_MS + 1;
    const same: ContextProbe = { at: r.now.t, headSha: SHA_A, updatedAt: "2026-01-01T00:00:00Z", checks: "FAILURE", mergeStateStatus: "BLOCKED", immutable: false };

    r.reply.probe = same;
    await s.get("o/r", 7, false);
    expect(r.calls.graphql).toBe(1);

    r.reply.probe = { ...same, headSha: SHA_B };
    r.reply.raw = raw({ headSha: SHA_B });
    await s.get("o/r", 7, false);
    expect(r.calls.graphql).toBe(2);
  });

  test("a write marks the bundle, and the next read builds again once", async () => {
    const r = rig();
    const s = new PrContextStore(r.deps);
    await s.get("o/r", 7, false);

    expect(s.invalidate("o/r", [7])).toBe(1);
    await s.get("o/r", 7, false);
    await s.get("o/r", 7, false);
    expect(r.calls.graphql).toBe(2);
  });

  test("a write with no PR numbers marks every bundle of the repo, and only its own", async () => {
    const r = rig();
    const s = new PrContextStore(r.deps);
    await s.get("o/r", 7, false);
    r.reply.raw = raw({ pr: 8 });
    await s.get("o/r", 8, false);
    r.files.set("x/y#1", { ...r.files.get("o/r#7")!, slug: "x/y", pr: 1 });

    expect(s.invalidate("o/r")).toBe(2);
    expect(s.stats().dirty).toBe(2);
  });

  test("a finished PR is never read again, and an unchanged failing check keeps its log with no log call", async () => {
    const r = rig();
    r.reply.raw = raw({ state: "MERGED" });
    const s = new PrContextStore(r.deps);
    await s.get("o/r", 7, false);
    r.now.t += 30 * 24 * 3600_000;
    await s.get("o/r", 7, false);
    expect(r.calls.graphql).toBe(1);

    await s.get("o/r", 7, true);
    expect(r.calls.logs.length).toBe(1);
  });
});

describe("PrContextStore when GitHub is slow or failing", () => {
  test("a rate-limit pause serves the held bundle as stale and never calls GitHub", async () => {
    const r = rig();
    const s = new PrContextStore(r.deps);
    await s.get("o/r", 7, false);
    r.now.t += UNPROBED_TTL_MS + 1;
    r.reply.paused = "gh is paused until 12:00";
    const out = await s.get("o/r", 7, true);

    expect(out).toMatchObject({ ok: true, stale: true, note: "gh is paused until 12:00" });
    expect(r.calls.graphql).toBe(1);
  });

  test("a pause with nothing held is a failure that says paused", async () => {
    const r = rig();
    r.reply.paused = "gh is paused";

    expect(await new PrContextStore(r.deps).get("o/r", 7, false)).toEqual({ ok: false, reason: "gh is paused", paused: true });
  });

  test("a failed read serves the held bundle as stale, or fails with the reason", async () => {
    const r = rig();
    const s = new PrContextStore(r.deps);
    r.reply.fail = "GitHub reply was not JSON";
    expect(await s.get("o/r", 7, false)).toEqual({ ok: false, reason: "GitHub reply was not JSON" });

    r.reply.fail = undefined;
    await s.get("o/r", 7, false);
    r.reply.fail = "boom";
    expect(await s.get("o/r", 7, true)).toMatchObject({ ok: true, stale: true, note: "boom" });
  });

  test("a log that cannot be read is named on the check, and the bundle still builds", async () => {
    const r = rig();
    r.reply.logs = { ok: false, reason: "rate limited", paused: true };
    const out = await new PrContextStore(r.deps).get("o/r", 7, false);

    expect(out.ok && out.bundle.failing[0]).toMatchObject({ name: "build", logError: "rate limited" });
    expect(out.ok && out.bundle.failing[0]!.logTail).toBeUndefined();
  });

});

describe("PrContextStore log reads and sharing", () => {
  test("a check with no Actions link has no log to read", async () => {
    const r = rig();
    r.reply.raw = raw({ rows: [{ name: "ci/legacy", state: "FAILURE", bucket: "fail", link: "https://ci.example.com/1" }] });
    const out = await new PrContextStore(r.deps).get("o/r", 7, false);

    expect(out.ok && out.bundle.failing[0]!.logError).toContain("not a GitHub Actions check");
    expect(r.calls.logs).toEqual([]);
  });

  test("reads at most MAX_LOGS logs", async () => {
    const r = rig();
    r.reply.raw = raw({ rows: Array.from({ length: MAX_LOGS + 3 }, (_, i) => ({ name: "c" + i, state: "FAILURE", bucket: "fail" as const, link: "https://github.com/o/r/actions/runs/1/job/" + (10 + i) })) });
    await new PrContextStore(r.deps).get("o/r", 7, false);

    const out = await new PrContextStore(r.deps).get("o/r", 7, false);

    expect(r.calls.logs.length).toBe(MAX_LOGS);
    expect(out.ok && out.bundle.truncated).toContain("failing");
  });

  test("plain callers that ask together share one read", async () => {
    const r = rig();
    const s = new PrContextStore(r.deps);
    await Promise.all([s.get("o/r", 7, false), s.get("o/r", 7, false)]);

    expect(r.calls.graphql).toBe(1);
  });

  test("a forced read behind one already out starts after it and is not joined to it", async () => {
    const r = rig();
    const s = new PrContextStore(r.deps);
    await Promise.all([s.get("o/r", 7, false), s.get("o/r", 7, true)]);

    expect(r.calls.graphql).toBe(2);
  });

  test("a bundle that cannot be saved is still served, with a note", async () => {
    const r = rig();
    r.deps.write = () => {
      throw new Error("disk full");
    };

    const out = await new PrContextStore(r.deps).get("o/r", 7, false);

    expect(out).toMatchObject({ ok: true, ageMs: 0, note: "bundle built but not saved: disk full" });
  });

  test("a write that lands while a read is out is not cleared by it", async () => {
    const r = rig();
    const s = new PrContextStore(r.deps);
    const inner = r.deps.graphql;
    r.deps.graphql = async (slug, pr) => {
      s.invalidate(slug, [pr]);

      return inner(slug, pr);
    };

    await s.get("o/r", 7, false);
    r.deps.graphql = inner;
    await s.get("o/r", 7, false);
    expect(r.calls.graphql).toBe(2);
  });
});
