import { describe, expect, test } from "bun:test";
import { CheckBucket } from "../src/pr-checks";
import { CONTEXT_VERSION, type ContextThread, type PrContext } from "../src/pr-context";
import { type StatusFacts, statusOf, WatchState } from "../src/pr-status";
import { statusFor, type StatusDeps } from "../src/pr-status-cmd";

const bundle = (over: Partial<PrContext> = {}): PrContext => ({
  v: CONTEXT_VERSION,
  slug: "o/app",
  pr: 7,
  title: "t",
  state: "OPEN",
  url: "https://github.com/o/app/pull/7",
  headSha: "h1",
  baseRef: "main",
  baseSha: "b1",
  mergeable: "MERGEABLE",
  mergeStateStatus: "CLEAN",
  checks: "SUCCESS",
  updatedAt: "u",
  builtAt: 0,
  key: "k",
  threads: [],
  reviews: [],
  requested: [],
  rows: [{ name: "build", bucket: CheckBucket.Pass, link: "l" }],
  failing: [],
  conflict: { known: true, behind: 0, ahead: 1, conflicts: false, files: [] },
  truncated: [],
  ...over,
});

const facts = (over: Partial<StatusFacts> = {}): StatusFacts => ({ repo: "app", spent: () => 0, watch: WatchState.None, ageMs: 5_000, ...over });

const thread = (id: string, bot: boolean, body = "fix this\nmore"): ContextThread => ({ id, path: "a.ts", line: 3, outdated: false, hunk: "", author: bot ? "copilot" : "ann", bot, comments: [{ id: id + "c", author: "x", bot, body, createdAt: "", updatedAt: "" }] });

describe("statusOf", () => {
  test("a clean PR is ready", () => {
    const s = statusOf(bundle(), facts());

    expect(s.next.action).toBe("ready");
    expect(s.checks).toMatchObject({ rollup: "SUCCESS", passed: 1, pending: [], failed: [] });
    expect(s.ageSeconds).toBe(5);
  });

  test("conflicts come before everything else, behind next", () => {
    const conflict = statusOf(bundle({ conflict: { known: true, behind: 2, ahead: 1, conflicts: true, files: ["a.ts"] }, threads: [thread("T", true)] }), facts());

    expect(conflict.next).toMatchObject({ action: "merge-main", command: "/merge-main" });
    expect(conflict.base).toMatchObject({ behind: 2, conflicts: true, files: ["a.ts"] });
    expect(statusOf(bundle({ conflict: { known: true, behind: 3, ahead: 1, conflicts: false, files: [] } }), facts()).next.why).toContain("behind main by 3");
  });

  test("an unpushed HEAD is named; no local head is null", () => {
    expect(statusOf(bundle(), facts({ localHead: "h0" })).next.action).toBe("push");
    expect(statusOf(bundle(), facts({ localHead: "h1" })).pushed).toBe(true);
    expect(statusOf(bundle(), facts()).pushed).toBeNull();
  });

  test("an infra failure with reruns left is rerun, once spent it is fix-ci", () => {
    const b = bundle({ checks: "FAILURE", rows: [{ name: "build", bucket: CheckBucket.Fail, link: "l" }], failing: [{ name: "build", state: "FAILURE", link: "l", logTail: "error: ETIMEDOUT\nx" }] });
    const fresh = statusOf(b, facts());

    expect(fresh.checks.failed[0]).toMatchObject({ name: "build", class: "infra", rerunsLeft: 2 });
    expect(fresh.next).toMatchObject({ action: "rerun", command: 'overbridge ci rerun app --pr 7 --check "build"' });
    expect(statusOf(b, facts({ spent: () => 2 })).next.action).toBe("fix-ci");
  });

  test("a failure with no log is class fail, tail null", () => {
    const s = statusOf(bundle({ checks: "FAILURE", rows: [{ name: "t", bucket: CheckBucket.Fail, link: "l" }] }), facts());

    expect(s.checks.failed[0]).toMatchObject({ class: "fail", logTail: null });
    expect(s.next.command).toContain("ci logs app --pr 7");
  });

  test("gates are split from pending; pending waits", () => {
    const rows = [
      { name: "ci / gate", bucket: CheckBucket.Pending, link: "g" },
      { name: "lint", bucket: CheckBucket.Pending, link: "l" },
    ];

    const s = statusOf(bundle({ checks: "PENDING", rows }), facts({ gates: /gate/ }));

    expect(s.checks.gates).toEqual([{ name: "ci / gate", bucket: "pending" }]);
    expect(s.checks.pending).toEqual(["lint"]);
    expect(s.next.action).toBe("wait");
  });

  test("threads split bot and human with a first line; bot feedback before human", () => {
    const s = statusOf(bundle({ threads: [thread("H", false), thread("B", true)] }), facts());

    expect(s.threads.bot.map((t) => t.id)).toEqual(["B"]);
    expect(s.threads.human).toEqual([{ id: "H", path: "a.ts", line: 3, outdated: false, first: "fix this" }]);
    expect(s.next.action).toBe("resolve-feedback");
    expect(statusOf(bundle({ threads: [thread("H", false)] }), facts()).next.action).toBe("address-review");
  });

  test("a review in flight waits; latest review per author", () => {
    const reviews = [
      { id: "1", author: "bot", bot: true, state: "COMMENTED", body: "", submittedAt: "1" },
      { id: "2", author: "ann", bot: false, state: "APPROVED", body: "", submittedAt: "2" },
      { id: "3", author: "bot", bot: true, state: "APPROVED", body: "", submittedAt: "3" },
    ];

    const s = statusOf(bundle({ reviews, requested: [{ login: "copilot", bot: true }] }), facts({ watch: WatchState.Watching }));

    expect(s.reviews.latest).toEqual([
      { author: "ann", bot: false, state: "APPROVED" },
      { author: "bot", bot: true, state: "APPROVED" },
    ]);
    expect(s.reviews.inFlight).toEqual(["copilot"]);
    expect(s.next.action).toBe("wait");
    expect(s.watch).toBe("watching");
  });

  test("a merged PR has nothing to do; a blocked clean one waits on a rule", () => {
    expect(statusOf(bundle({ state: "MERGED" }), facts()).next.action).toBe("none");
    expect(statusOf(bundle({ mergeStateStatus: "BLOCKED" }), facts()).next.why).toContain("approval");
  });
});

describe("statusFor", () => {
  const target = { slug: "o/app", pr: 7, dir: "/ws/app" };

  interface Seen {
    fresh?: boolean;
    key?: string;
  }

  const deps = (reply: Awaited<ReturnType<StatusDeps["context"]>>, seen: Seen = {}): StatusDeps => ({
    context: async (_s, _p, fresh) => {
      seen.fresh = fresh;

      return reply;
    },
    gates: () => [],
    spent: (key) => {
      seen.key = key;

      return 1;
    },
    watch: () => WatchState.Paused,
  });

  test("passes fresh through and keys reruns by repo, PR and head", async () => {
    const seen: Seen = {};
    const b = bundle({ checks: "FAILURE", rows: [{ name: "build", bucket: CheckBucket.Fail, link: "l" }] });
    const out = await statusFor(target, true, deps({ ok: true, bundle: b, ageMs: 1000 }, seen));

    expect(seen).toEqual({ fresh: true, key: "o/app#7@h1|build" });
    expect(out).toMatchObject({ ok: true, watch: "paused" });
    expect(out.ok && out.checks.failed[0]?.rerunsLeft).toBe(1);
  });

  test("a stale reply keeps its note", async () => {
    const out = await statusFor(target, false, deps({ ok: true, bundle: bundle(), ageMs: 1, stale: true, note: "gh is paused" }));

    expect(out).toMatchObject({ ok: true, note: "stale: gh is paused" });
  });

  test("no bundle is {ok:false, step, done, next}", async () => {
    expect(await statusFor(target, false, deps({ ok: false, reason: "no PR" }))).toEqual({ ok: false, step: "context", error: "no context for o/app#7: no PR", done: [], next: "overbridge pr status app --pr 7 --fresh" });
  });
});
