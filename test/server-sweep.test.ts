import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cachedExec, PR_FACT_TTL_MS } from "../src/cleanup-gather";
import { createHandler } from "../src/server";
import { createSweeper, type SweeperDeps } from "../src/server-sweep";
import { readState, withState } from "../src/state";
import { claimSweep, createSweepTrigger, MERGE_SWEEP_MS, SERVER_CHECK_MS } from "../src/sweep-trigger";
import type { RunResult } from "../src/util";

const deps = (o: Partial<SweeperDeps> = {}): SweeperDeps => ({
  claim: () => true,
  sweep: async () => undefined,
  now: () => 1000,
  log: () => undefined,
  ...o,
});

describe("createSweeper", () => {
  test("does nothing while the interval is not due", async () => {
    let swept = 0;
    const s = createSweeper(deps({ claim: () => false, sweep: async () => void swept++ }));
    expect(await s.tick()).toBe(false);
    expect(swept).toBe(0);
    expect(s.stats().runs).toBe(0);
  });

  test("records a sweep that took the claim, ok or not, and none that did not", async () => {
    const seen: [number, boolean][] = [];
    let now = 1000;
    const job = (ms: number, ok: boolean) => void seen.push([ms, ok]);
    const tickWith = (o: Partial<SweeperDeps>) => createSweeper(deps({ now: () => (now += 50), job, ...o })).tick();

    await tickWith({});
    await tickWith({ sweep: async () => { throw new Error("boom"); } });
    await tickWith({ claim: () => false });

    expect(seen).toEqual([[50, true], [50, false]]);
  });
});

describe("createSweeper under overlap and failure", () => {
  test("a tick during a running sweep is skipped, never stacked", async () => {
    let release = () => {};
    let claims = 0;

    const s = createSweeper(
      deps({
        claim: () => (claims++, true),
        sweep: () => new Promise<void>((r) => (release = r)),
      }),
    );

    const first = s.tick();
    expect(s.busy).toBe(true);
    expect(await s.tick()).toBe(false);
    expect(claims).toBe(1);
    release();
    await first;
    expect(s.busy).toBe(false);
  });

  test("a claim that throws is recorded and does not reject", async () => {
    const s = createSweeper(deps({ claim: () => { throw new Error("state.json: bad"); } }));
    expect(await s.tick()).toBe(false);
    expect(s.stats().lastError).toBe("state.json: bad");
    expect(s.busy).toBe(false);
  });

  test("a sweep that fails is recorded and the next one runs", async () => {
    const logged: string[] = [];
    let boom = true;

    const s = createSweeper(deps({ log: (m) => logged.push(m), sweep: async () => { if (boom) throw new Error("state unreadable"); } }));

    await s.tick();
    expect(s.stats().lastError).toBe("state unreadable");
    expect(logged[0]).toContain("state unreadable");
    boom = false;
    await s.tick();
    expect(s.stats().lastError).toBeUndefined();
    expect(s.stats().runs).toBe(2);
  });
});

describe("claimSweep", () => {
  test("one sidebar takes each interval; the others skip until it passes", () => {
    const start = 4_000_000_000_000;
    expect(claimSweep(start)).toBe(true);
    expect(claimSweep(start + 1)).toBe(false);
    expect(claimSweep(start + MERGE_SWEEP_MS - 1)).toBe(false);
    expect(claimSweep(start + MERGE_SWEEP_MS)).toBe(true);
  });

  test("a stamp from a clock that ran ahead expires, so the sweep still runs", () => {
    const now = 1_800_000_000_000;
    withState((s) => {
      s.mergeSweepAt = now + 9 * 3_600_000;
    });
    expect(claimSweep(now)).toBe(true);
    expect(readState().mergeSweepAt).toBe(now);
    expect(claimSweep(now + 1)).toBe(false);
  });
});

describe("GET /sweep", () => {
  type HandlerDeps = Parameters<typeof createHandler>[0];

  // SAFETY: no test here reaches `refreshTop`, so its `never` result is never read.
  const refreshTop = async () => ({}) as never;

  const handler = (extra: Partial<HandlerDeps>) =>
    createHandler({ refreshTop, refreshPerf: async () => 0, workspaceExists: () => true, cacheFileAt: () => 0, version: "v", onVersionMismatch: () => undefined, ...extra });

  test("answers that the server owns the sweep, with its counters", async () => {
    const h = handler({ sweepStats: () => ({ runs: 3 }), sweepBusy: () => true });
    const res = await h.handle(new Request("http://x/sweep"));
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ owner: true, runs: 3 });
    expect(h.busy()).toBe(true);
  });

  test("404 when the server has no sweep, so a sidebar sweeps itself", async () => {
    expect((await handler({}).handle(new Request("http://x/sweep"))).status).toBe(404);
  });
});

describe("createSweepTrigger", () => {
  const make = (owns: () => Promise<boolean>) => {
    const t = { now: 0, claims: 0, starts: 0, asks: 0 };

    const trigger = createSweepTrigger({
      serverOwns: () => (t.asks++, owns()),
      claim: () => (t.claims++, true),
      start: () => void t.starts++,
      now: () => t.now,
    });

    return { t, trigger };
  };

  const settle = () => new Promise((r) => setTimeout(r, 0));

  test("before the server has answered a poll does nothing, so it cannot start a sweep the server would batch", () => {
    const { t, trigger } = make(async () => true);
    trigger();
    expect(t.claims).toBe(0);
    expect(t.starts).toBe(0);
  });

  test("once the server answers it owns the sweep, and the sidebar never claims or spawns", async () => {
    const { t, trigger } = make(async () => true);
    trigger();
    await settle();
    t.now = 1000;
    trigger();
    trigger();
    expect(t.claims).toBe(0);
    expect(t.starts).toBe(0);
  });

  test("with the server down the sidebar falls back to claim and spawn on every turn", async () => {
    const { t, trigger } = make(async () => false);
    trigger();
    await settle();
    t.now = 1000;
    trigger();
    trigger();
    expect(t.starts).toBe(2);
  });

  test("a failed ask counts as the server being down", async () => {
    const { t, trigger } = make(async () => {
      throw new Error("socket");
    });

    trigger();
    await settle();
    t.now = 1;
    trigger();
    expect(t.starts).toBe(1);
  });

  test("asks the server at most once per check interval", async () => {
    const { t, trigger } = make(async () => true);
    trigger();
    await settle();
    t.now = SERVER_CHECK_MS - 1;
    trigger();
    expect(t.asks).toBe(1);
    t.now = SERVER_CHECK_MS;
    trigger();
    expect(t.asks).toBe(2);
  });

  test("does not ask again while an answer is pending", () => {
    const { t, trigger } = make(() => new Promise<boolean>(() => undefined));
    trigger();
    t.now = SERVER_CHECK_MS * 5;
    trigger();
    expect(t.asks).toBe(1);
  });
});

describe("cachedExec", () => {
  let tmp: string;
  const saved = process.env.OVERBRIDGE_ROOT;
  beforeEach(() => {
    tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-ce-")));
    process.env.OVERBRIDGE_ROOT = tmp;
  });
  afterEach(() => {
    saved === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved);
    rmSync(tmp, { recursive: true, force: true });
  });

  const ok = (stdout: string): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });
  const fail: RunResult = { ok: false, code: 1, stdout: "", stderr: "boom" };
  const view = ["gh", "pr", "view", "12", "--json", "state"];

  test.each([
    ["repos/{owner}/{repo}/pulls?head={owner}:feat%2Fx&state=all", 1],
    ["repos/{owner}/{repo}/pulls/12/files", 2],
  ])("gh api %s is read %d time(s) for two calls", (path, expected) => {
    let calls = 0;
    const exec = cachedExec(() => (calls++, ok("{}")), () => 0, new Map());
    exec(["gh", "api", path], "/a");
    exec(["gh", "api", path], "/a");
    expect(calls).toBe(expected);
  });

  test("a REST PR read is cached like a gh pr read", () => {
    let calls = 0;
    const exec = cachedExec(() => (calls++, ok("{}")), () => 0, new Map());
    const rest = ["gh", "api", "repos/{owner}/{repo}/pulls/12"];
    exec(rest, "/a");
    exec(rest, "/a");
    exec(["gh", "api", "search/issues?q=repo:{owner}/{repo}+is:pr+12&per_page=30"], "/a");
    exec(["gh", "api", "search/issues?q=repo:{owner}/{repo}+is:pr+12&per_page=30"], "/a");
    expect(calls).toBe(2);
  });

  test("a PR read is made once per TTL, per command and directory", () => {
    let calls = 0;
    let t = 0;
    const exec = cachedExec(() => (calls++, ok("{}")), () => t, new Map());
    exec(view, "/a");
    exec(view, "/a");
    expect(calls).toBe(1);
    exec(view, "/b");
    expect(calls).toBe(2);
    t = PR_FACT_TTL_MS;
    exec(view, "/a");
    expect(calls).toBe(3);
  });

  test("git and other gh calls always run", () => {
    let calls = 0;
    const exec = cachedExec(() => (calls++, ok("x")));
    exec(["git", "status"], "/a");
    exec(["git", "status"], "/a");
    exec(["gh", "pr", "merge", "1"], "/a");
    exec(["gh", "pr", "merge", "1"], "/a");
    expect(calls).toBe(4);
  });

  test("a failed read is returned as the failure, never cached, and never answered from an old success", () => {
    let t = 0;
    let next: RunResult = ok("old");
    const exec = cachedExec(() => next, () => t, new Map());
    expect(exec(view, "/a").stdout).toBe("old");
    t = PR_FACT_TTL_MS + 1;
    next = fail;
    expect(exec(view, "/a")).toEqual(fail);
    expect(exec(view, "/a")).toEqual(fail);
  });

  test("the PR commits lookup is cached too", () => {
    let calls = 0;
    const exec = cachedExec(() => (calls++, ok("[]")), Date.now, new Map());
    exec(["gh", "api", "repos/{owner}/{repo}/commits/abc/pulls"], "/a");
    exec(["gh", "api", "repos/{owner}/{repo}/commits/abc/pulls"], "/a");
    expect(calls).toBe(1);
  });

  test("expired reads are dropped as new ones are stored", () => {
    let t = 0;
    const store = new Map<string, { at: number; stdout: string }>();
    const exec = cachedExec(() => ok("{}"), () => t, store);
    exec(view, "/a");
    exec(view, "/b");
    expect(store.size).toBe(2);
    t = PR_FACT_TTL_MS;
    exec(view, "/c");
    expect([...store.keys()].map((k) => k.split("\0")[0])).toEqual(["/c"]);
  });
});
