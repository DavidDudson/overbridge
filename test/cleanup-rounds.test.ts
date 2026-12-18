import { describe, expect, test } from "bun:test";
import { cachedExec, gatherFacts, type GatherDeps, type PrFactEntry, type Target } from "../src/cleanup-gather";
import { type Exec, scanInRounds } from "../src/cleanup-rounds";
import { classify } from "../src/cleanup-scan";
import type { RunResult } from "../src/util";
import { githubProvider } from "../src/pm/github";
import { ItemStatus } from "../src/pm/provider";
import { fakeProvider } from "./helpers/fake-provider";

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });
const failed = (stderr = "boom"): RunResult => ({ ok: false, code: 1, stdout: "", stderr });
const pull = (number: number, ref: string, merged: boolean) => JSON.stringify({ number, state: merged ? "closed" : "open", merged_at: merged ? "2026-11-10T00:00:00Z" : null, head: { ref }, html_url: `https://gh.test/pull/${number}`, title: "" });
const wt = (n: number) => `/w/ws${n}/app`;

/** Every reply the fake world holds, keyed by the full command line; a missing one fails. */
function world(extra: Record<string, RunResult> = {}) {
  const replies = {
    "gh api repos/{owner}/{repo}/pulls/1": ok(pull(1, "feat/1-a", true)),
    "gh api repos/{owner}/{repo}/pulls/2": ok(pull(2, "feat/2-b", false)),
    "gh api repos/{owner}/{repo}/pulls/3": failed("HTTP 502"),
    "gh api repos/{owner}/{repo}/pulls?head={owner}:task%2Fspike&state=all": ok("[]"),
    "gh api search/issues?q=repo:{owner}/{repo}+is:pr+2&per_page=30": ok(JSON.stringify({ items: [] })),
    "gh api search/issues?q=repo:{owner}/{repo}+is:pr+1&per_page=30": ok(JSON.stringify({ items: [] })),
    "gh issue view 1 -R o/r --json state -q .state": ok("CLOSED"),
    ...extra,
  } satisfies Record<string, RunResult>;

  const known = new Map<string, RunResult>(Object.entries(replies));

  const git = (cwd: string, args: string) => {
    if (args === "branch --show-current") return ok("feat");

    if (args === "status --porcelain") return ok();

    if (args.startsWith("rev-list --count origin/main..HEAD")) return ok("1");

    if (args.startsWith("rev-list --count HEAD --not")) return ok("0");

    if (args === "rev-parse HEAD") return ok(`sha-${cwd}`);

    return ok();
  };

  const answer = (cmd: string[], cwd: string): RunResult => (cmd[0] === "git" ? git(cwd, cmd.slice(3).join(" ")) : (known.get(cmd.join(" ")) ?? failed(`unexpected: ${cmd.join(" ")}`)));
  const syncCalls: string[] = [];
  const asyncCalls: string[] = [];
  let live = 0;
  let peak = 0;

  return {
    sync: (cmd: string[], cwd: string) => {
      syncCalls.push(cmd.join(" "));

      return answer(cmd, cwd);
    },
    async: async (cmd: string[], cwd: string) => {
      asyncCalls.push(cmd.join(" "));
      peak = Math.max(peak, ++live);
      await new Promise((r) => setTimeout(r, 2));
      live--;

      return answer(cmd, cwd);
    },
    syncCalls,
    asyncCalls,
    peak: () => peak,
  };
}

const target = (n: number, pr: number | undefined, branch = `feat/${n}-x`): Target => ({ ws: `ws${n}`, orphan: false, repos: [{ repo: "app", wt: wt(n), claim: pr === undefined ? { branch } : { branch, pr } }] });

const baseDeps = (exec: Exec): GatherDeps => ({
  exec,
  provider: () => fakeProvider([{ id: "1", title: "One", url: "" }], "github", []),
  defaultRef: () => "origin/main",
  agent: () => "idle",
  stacked: () => false,
  strayFiles: () => [],
  openProposals: () => 0,
});

const scanOf = (targets: Target[]) => (exec: Exec) => targets.map((t) => classify(gatherFacts(t, baseDeps(exec))));

const verdicts = (f: ReturnType<ReturnType<typeof scanOf>>) => f.map((x) => [x.ws, x.verdict, x.reason, x.problems.length > 0]);

describe("scanInRounds", () => {
  test("gives the same findings as the serial scan, with failed reads still keeping the workspace", async () => {
    const targets = [target(1, 1), target(2, 2), target(3, 3), target(4, undefined, "task/spike")];
    const w = world();
    const serial = scanOf(targets)(w.sync);
    const fast = world();
    const { result } = await scanInRounds({ scan: scanOf(targets), cache: (inner) => inner, sync: fast.sync, async: fast.async });

    expect(verdicts(result)).toEqual(verdicts(serial));
    expect(result.find((f) => f.ws === "ws3")?.problems.join()).toContain("could not be read");
  });

  test("distinct reads run together up to the limit", async () => {
    const targets = Array.from({ length: 6 }, (_, i) => target(i + 1, i % 2 === 0 ? 1 : 2));
    const w = world();
    const { result } = await scanInRounds({ scan: scanOf(targets), cache: (inner) => inner, sync: w.sync, async: w.async, concurrency: 3 });

    expect(result).toHaveLength(6);
    expect(w.peak()).toBeGreaterThan(1);
    expect(w.peak()).toBeLessThanOrEqual(3);
  });

  test("answers from the store without a network read, and stores what it fetched", async () => {
    const targets = [target(1, 1), target(2, 2)];
    const store = new Map<string, PrFactEntry>();
    const first = world();
    await scanInRounds({ scan: scanOf(targets), cache: (inner) => cachedExec(inner, () => 0, store, 1000), sync: first.sync, async: first.async });
    const second = world();
    const again = await scanInRounds({ scan: scanOf(targets), cache: (inner) => cachedExec(inner, () => 10, store, 1000), sync: second.sync, async: second.async });

    expect(first.asyncCalls.length).toBeGreaterThan(0);
    expect(second.asyncCalls).toEqual([]);
    expect(again.rounds).toBe(1);
  });

  test("a failed read is answered as the failure, not retried for ever", async () => {
    const w = world();
    const { rounds, result } = await scanInRounds({ scan: scanOf([target(3, 3)]), cache: (inner) => inner, sync: w.sync, async: w.async });

    expect(rounds).toBeLessThan(6);
    expect(w.asyncCalls.filter((c) => c.endsWith("pulls/3"))).toHaveLength(1);
    expect(result[0]?.reason).not.toBe("merged");
  });

  test("git is read once per scan, not once per pass", async () => {
    const w = world();
    await scanInRounds({ scan: scanOf([target(1, 1), target(2, 2)]), cache: (inner) => inner, sync: w.sync, async: w.async });

    expect(w.syncCalls.filter((c) => c.endsWith("status --porcelain")).length).toBe(2);
  });

  test("stops at the pass limit and keeps keep-verdicts rather than guessing", async () => {
    const w = world();
    const { rounds, result } = await scanInRounds({ scan: scanOf([target(1, 1)]), cache: (inner) => inner, sync: w.sync, async: w.async, maxRounds: 1 });

    expect(rounds).toBe(1);
    expect(result[0]?.verdict).toBe("keep");
  });

});

describe("scanInRounds provider and failure reads", () => {
  test("an item status read by the provider goes through exec: overlapped, stored, and a failure while pending", async () => {
    const store = new Map<string, PrFactEntry>();
    const seen: (string | undefined)[] = [];

    const scan = (exec: Exec) => {
      const status = githubProvider({ name: "github", project: "o/r" }, wt(1), (cmd) => exec(cmd, wt(1))).status("1");
      seen.push(status);

      return status;
    };

    const first = world();
    const { result } = await scanInRounds({ scan, cache: (inner) => cachedExec(inner, () => 0, store, 1000), sync: first.sync, async: first.async });
    const second = world();
    await scanInRounds({ scan, cache: (inner) => cachedExec(inner, () => 10, store, 1000), sync: second.sync, async: second.async });

    expect(seen[0]).toBeUndefined();
    expect(result).toBe(ItemStatus.Done);
    expect(first.asyncCalls).toEqual(["gh issue view 1 -R o/r --json state -q .state"]);
    expect(second.asyncCalls).toEqual([]);
  });

  test("a read whose spawn throws is a failed read, not a failed scan", async () => {
    const w = world();

    const { result, unanswered } = await scanInRounds({
      scan: scanOf([target(1, 1)]),
      cache: (inner) => inner,
      sync: w.sync,
      async: () => Promise.reject(new Error("spawn gh ENOENT")),
    });

    expect(result[0]?.verdict).toBe("keep");
    expect(result[0]?.problems.join()).toContain("spawn gh ENOENT");
    expect(unanswered).toBe(0);
  });

  test("a failed read of a commit's PRs is stored for the TTL, a failed PR read is not", () => {
    const store = new Map<string, PrFactEntry>();
    let calls = 0;

    const exec = cachedExec(() => {
      calls++;

      return failed("HTTP 422");
    }, () => 0, store, 1000);

    exec(["gh", "api", "repos/{owner}/{repo}/commits/abc123/pulls"], "/w");
    exec(["gh", "api", "repos/{owner}/{repo}/commits/abc123/pulls"], "/w");
    exec(["gh", "api", "repos/{owner}/{repo}/pulls/9"], "/w");
    exec(["gh", "api", "repos/{owner}/{repo}/pulls/9"], "/w");

    expect(calls).toBe(3);
    expect(exec(["gh", "api", "repos/{owner}/{repo}/commits/abc123/pulls"], "/w").ok).toBe(false);
  });
});
