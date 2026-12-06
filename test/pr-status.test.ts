import { describe, expect, test } from "bun:test";
import { CheckBucket } from "../src/pr-checks";
import { CONTEXT_VERSION, type ContextThread, type PrContext } from "../src/pr-context";
import { type StatusFacts, shellWord, statusOf, WatchState } from "../src/pr-status";
import { prStatus, statusFor, type StatusDeps } from "../src/pr-status-cmd";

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

const facts = (over: Partial<StatusFacts> = {}): StatusFacts => ({ repo: "app", rerunsSpent: () => 0, watch: WatchState.None, fresh: false, ageMs: 5_000, ...over });

const thread = (id: string, bot: boolean, body = "fix this\nmore"): ContextThread => ({ id, path: "a.ts", line: 3, outdated: false, hunk: "", author: bot ? "copilot" : "ann", bot, comments: [{ id: id + "c", author: "x", bot, body, createdAt: "", updatedAt: "" }] });

describe("statusOf", () => {
  test("a clean PR is ready", () => {
    const s = statusOf(bundle(), facts());

    expect(s.next.action).toBe("ready");
    expect(s.checks).toMatchObject({ rollup: "SUCCESS", passed: 1, pending: [], failed: [] });
    expect(s.ageSeconds).toBe(5);
  });

  test("conflicts come before everything else; behind alone is only a step when the repo requires it", () => {
    const conflict = statusOf(bundle({ conflict: { known: true, behind: 2, ahead: 1, conflicts: true, files: ["a.ts"] }, threads: [thread("T", true)] }), facts());

    expect(conflict.next).toMatchObject({ action: "merge-main", command: "/merge-main" });
    expect(conflict.base).toMatchObject({ behind: 2, conflicts: true, files: ["a.ts"] });
    const behind = bundle({ conflict: { known: true, behind: 3, ahead: 1, conflicts: false, files: [] } });

    expect(statusOf(behind, facts()).next.action).toBe("ready");
    expect(statusOf({ ...behind, mergeStateStatus: "BEHIND" }, facts()).next.why).toContain("behind main by 3");
  });

  test("DIRTY is a conflict even when the server could not measure one", () => {
    const s = statusOf(bundle({ mergeStateStatus: "DIRTY", conflict: { known: false, reason: "not cloned" } }), facts());

    expect(s.next).toMatchObject({ action: "merge-main", command: "/merge-main" });
  });

  test("a cut-short or stale bundle is never ready; it asks for a fresh read", () => {
    const stale = statusOf(bundle(), facts({ note: "stale: gh is paused" }));

    expect(stale.next).toMatchObject({ action: "refresh", command: "overbridge pr status app --pr 7 --fresh" });
    // a fresh read cannot cut-short or stale less: the next step is then by hand, never another refresh
    expect(statusOf(bundle(), facts({ note: "stale: gh is paused", fresh: true })).next.action).toBe("verify");
    expect(statusOf(bundle({ truncated: ["checks"] }), facts()).next.action).toBe("verify");
    expect(statusOf(bundle({ mergeStateStatus: "UNKNOWN" }), facts()).next.action).toBe("wait");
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
    expect(fresh.next).toMatchObject({ action: "rerun", command: "overbridge ci rerun app --pr 7 --check 'build'" });
    expect(statusOf(b, facts({ rerunsSpent: () => 2 })).next.action).toBe("fix-ci");
  });

  test("a check name is one shell word, so a hostile name cannot add a command", () => {
    const name = "x $(touch /tmp/p) 'q'";
    const b = bundle({ checks: "FAILURE", rows: [{ name, bucket: CheckBucket.Fail, link: "l" }], failing: [{ name, state: "FAILURE", link: "l", logTail: "ETIMEDOUT" }] });

    expect(statusOf(b, facts()).next.command).toBe("overbridge ci rerun app --pr 7 --check " + shellWord(name));
    expect(shellWord(name)).toBe("'x $(touch /tmp/p) '\\''q'\\'''");
  });

  test("a cancelled check counts as failed", () => {
    const s = statusOf(bundle({ checks: "FAILURE", rows: [{ name: "build", bucket: CheckBucket.Cancel, link: "l" }] }), facts());

    expect(s.checks.failed[0]).toMatchObject({ name: "build", class: "cancel" });
    expect(s.next.action).toBe("fix-ci");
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

  test("a gate that is the only pending check still waits", () => {
    const s = statusOf(bundle({ checks: "PENDING", rows: [{ name: "ci / gate", bucket: CheckBucket.Pending, link: "g" }] }), facts({ gates: /gate/ }));

    expect(s.checks.pending).toEqual([]);
    expect(s.next).toMatchObject({ action: "wait", why: "gate(s) pending: ci / gate" });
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

  test("a later comment does not hide an approval, and requested changes ask for work", () => {
    const rv = (id: string, state: string, at: string) => ({ id, author: "ann", bot: false, state, body: "", submittedAt: at });
    const approved = statusOf(bundle({ reviews: [rv("1", "APPROVED", "1"), rv("2", "COMMENTED", "2")] }), facts());

    expect(approved.reviews.latest).toEqual([{ author: "ann", bot: false, state: "APPROVED" }]);

    const changes = statusOf(bundle({ reviews: [rv("1", "CHANGES_REQUESTED", "1"), rv("2", "COMMENTED", "2")] }), facts());

    expect(changes.next).toMatchObject({ action: "address-review", why: "ann requested changes" });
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
    rerunsSpent: (key) => {
      seen.key = key;

      return 1;
    },
    watch: () => WatchState.Paused,
  });

  test("passes fresh through and keys reruns by repo, PR and head", async () => {
    const seen: Seen = {};
    const b = bundle({ checks: "FAILURE", rows: [{ name: "build", bucket: CheckBucket.Fail, link: "l" }] });
    const out = await statusFor(target, true, deps({ ok: true, bundle: b, ageMs: 1000 }, seen));

    expect(seen).toEqual({ fresh: true, key: "o/app#7@|build" });
    expect(out).toMatchObject({ ok: true, watch: "paused" });
    expect(out.ok && out.checks.failed[0]?.rerunsLeft).toBe(1);
  });

  test("a stale reply keeps its note", async () => {
    const out = await statusFor(target, false, deps({ ok: true, bundle: bundle(), ageMs: 1, stale: true, note: "gh is paused" }));

    expect(out).toMatchObject({ ok: true, note: "stale: gh is paused" });
  });

  test("the rerun key is the one ci rerun and ci wait write: the local head, empty when the worktree is not on the PR's branch", async () => {
    const seen: Seen = {};
    const b = bundle({ checks: "FAILURE", rows: [{ name: "build", bucket: CheckBucket.Fail, link: "l" }] });

    await statusFor({ ...target, head: "local1" }, false, deps({ ok: true, bundle: b, ageMs: 1 }, seen));
    expect(seen.key).toBe("o/app#7@local1|build");
  });

  test("unreadable gates or watch state do not hide the status; they are noted", async () => {
    const broken: StatusDeps = {
      ...deps({ ok: true, bundle: bundle(), ageMs: 1 }),
      gates: () => {
        throw new Error("bad overbridge.yml");
      },
      watch: () => {
        throw new Error("state unreadable");
      },
    };

    const out = await statusFor(target, false, broken);

    expect(out).toMatchObject({ ok: true, watch: "none", note: "ci.gates not read: bad overbridge.yml; watch state not read: state unreadable" });
  });

  test("prStatus turns a throwing target into {ok:false, step:target} on stdout and exits 0", async () => {
    const lines: string[] = [];

    const code = await prStatus(
      () => {
        throw new Error("app has no PR recorded");
      },
      false,
      "app",
      undefined,
      (line) => lines.push(line),
    );

    expect(code).toBe(0);
    expect(JSON.parse(lines.join(""))).toMatchObject({ ok: false, step: "target", error: "app has no PR recorded", next: "overbridge pr status app --pr <number>" });
  });

  test("no bundle is {ok:false, step, done, next}", async () => {
    expect(await statusFor(target, false, deps({ ok: false, reason: "no PR" }))).toEqual({ ok: false, step: "context", error: "no context for o/app#7: no PR", done: [], next: "overbridge pr status app --pr 7 --fresh" });
  });
});
