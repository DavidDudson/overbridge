import { describe, expect, test } from "bun:test";
import { ciWait, classify, exitCodeOf, FailClass, gatesRegex, looksInfra, RERUN_BUDGET, runIds, tailOf, type CiWaitDeps, type CiWaitOptions } from "../src/ci-wait";
import { CheckBucket, type CheckRow } from "../src/pr-checks";

const JOB = "https://github.com/o/r/actions/runs/11/job/22";
const row = (name: string, bucket: CheckBucket, link = `https://ci/${name}`): CheckRow => ({ name, state: bucket.toUpperCase(), bucket, link });

const OPTS: CiWaitOptions = { gates: undefined, intervalMs: 10, timeoutMs: 1000, rerun: true };

/** A fake clock that `sleep` advances, and `checks` read from a script: one entry per poll, the last repeated. */
function fake(script: (CheckRow[] | string)[], tails: Record<string, string> = {}) {
  let t = 0;
  let poll = 0;
  const reruns: string[] = [];
  const notes: string[] = [];
  const counts = new Map<string, number>();

  const deps: CiWaitDeps = {
    checks: async () => {
      const got = script[Math.min(poll++, script.length - 1)]!;

      return Array.isArray(got) ? { rows: got } : { error: got };
    },
    logTail: (r) => tails[r.name] ?? "",
    rerun: (r) => {
      reruns.push(r.name);

      return true;
    },
    spent: (n) => counts.get(n) ?? 0,
    spend: (n) => void counts.set(n, (counts.get(n) ?? 0) + 1),
    sleep: async (ms) => void (t += ms),
    now: () => t,
    note: (x) => void notes.push(x),
  };

  return { deps, reruns, notes, polls: () => poll };
}

describe("classification", () => {
  test.each([
    ["Error: connect ETIMEDOUT 1.2.3.4:443", true],
    ["curl: (22) The requested URL returned error: 503", true],
    ["Unable to download tool from https://x", true],
    ["The runner has received a shutdown signal", true],
    ["expected 1 to equal 2\n  at foo.test.ts:3", false],
    ["error TS2322: Type 'string' is not assignable", false],
    ["", false],
  ])("%j infra=%p", (tail, infra) => {
    expect(looksInfra(tail)).toBe(infra);
  });

  test("a cancelled run is cancel whatever its log says", () => {
    expect(classify(row("b", CheckBucket.Cancel), "ETIMEDOUT")).toBe(FailClass.Cancel);
  });

  test("run and job ids come from an Actions link only", () => {
    expect(runIds(JOB)).toEqual({ run: "11", job: "22" });
    expect(runIds("https://github.com/o/r/actions/runs/11")).toEqual({ run: "11" });
    expect(runIds("https://policy.example/x")).toBeUndefined();
  });

  test("tailOf keeps the last lines", () => {
    expect(tailOf("a\nb\nc\nd", 2)).toBe("c\nd");
  });

  test("gates join into one case-insensitive regex; none is undefined", () => {
    const g = gatesRegex(["policy-bot", "^visual"]);
    expect(g?.test("Policy-Bot")).toBe(true);
    expect(g?.test("Visual review")).toBe(true);
    expect(g?.test("build")).toBe(false);
    expect(gatesRegex([])).toBeUndefined();
  });
});

describe("ciWait", () => {
  test("waits through pending, then is green", async () => {
    const f = fake([[row("build", CheckBucket.Pending)], [row("build", CheckBucket.Pass)]]);
    const r = await ciWait(OPTS, f.deps);
    expect(r.green).toBe(true);
    expect(f.polls()).toBe(2);
    expect(exitCodeOf(r)).toBe(0);
  });

  test("a pending gate is reported but not waited on", async () => {
    const f = fake([[row("build", CheckBucket.Pass), row("policy-bot", CheckBucket.Pending, "https://policy")]]);
    const r = await ciWait({ ...OPTS, gates: gatesRegex(["policy-bot"]) }, f.deps);
    expect(r.green).toBe(true);
    expect(r.gates).toEqual([{ name: "policy-bot", bucket: CheckBucket.Pending, link: "https://policy" }]);
  });

  test("only a gate on the PR is not green", async () => {
    const f = fake([[row("policy-bot", CheckBucket.Pending)]]);
    const r = await ciWait({ ...OPTS, gates: gatesRegex(["policy-bot"]) }, f.deps);
    expect(r.green).toBe(false);
    expect(r.timedOut).toBe(false);
  });

  test("a real failure is reported with its class and log tail, and not rerun", async () => {
    const f = fake([[row("test", CheckBucket.Fail, JOB)]], { test: "expected 1 to equal 2" });
    const r = await ciWait(OPTS, f.deps);
    expect(r.green).toBe(false);
    expect(r.failed).toEqual([{ name: "test", class: "fail", link: JOB, logTail: "expected 1 to equal 2", reruns: 0 }]);
    expect(f.reruns).toEqual([]);
    expect(exitCodeOf(r)).toBe(1);
  });

  test("an infra failure is rerun, then the rerun's pass makes it green", async () => {
    const NEW = "https://github.com/o/r/actions/runs/11/job/33";

    const f = fake(
      [
        [row("test", CheckBucket.Fail, JOB)],
        // GitHub still shows the old attempt for a poll
        [row("test", CheckBucket.Fail, JOB)],
        [row("test", CheckBucket.Pending, NEW)],
        [row("test", CheckBucket.Pass, NEW)],
      ],
      { test: "Error: connect ETIMEDOUT" },
    );

    const r = await ciWait(OPTS, f.deps);
    expect(f.reruns).toEqual(["test"]);
    expect(r.rerun).toEqual(["test"]);
    expect(r.green).toBe(true);
  });

  test(`an infra failure that keeps failing is reported after ${RERUN_BUDGET} reruns`, async () => {
    const link = (n: number) => `https://github.com/o/r/actions/runs/11/job/${n}`;

    const f = fake(
      [[row("test", CheckBucket.Fail, link(1))], [row("test", CheckBucket.Fail, link(2))], [row("test", CheckBucket.Fail, link(3))]],
      { test: "ETIMEDOUT" },
    );

    const r = await ciWait(OPTS, f.deps);
    expect(f.reruns).toEqual(["test", "test"]);
    expect(r.failed.map((x) => [x.name, x.class, x.reruns])).toEqual([["test", "infra", 2]]);
    expect(r.green).toBe(false);
  });

  test("--no-rerun reports an infra failure at once", async () => {
    const f = fake([[row("test", CheckBucket.Fail, JOB)]], { test: "ETIMEDOUT" });
    const r = await ciWait({ ...OPTS, rerun: false }, f.deps);
    expect(f.reruns).toEqual([]);
    expect(r.failed[0]?.class).toBe("infra");
  });

  test("a rerun that gh refuses is a failure, not a wait", async () => {
    const f = fake([[row("test", CheckBucket.Fail, JOB)]], { test: "ETIMEDOUT" });
    f.deps.rerun = () => false;
    const r = await ciWait(OPTS, f.deps);
    expect(r.failed).toHaveLength(1);
  });

  test("an unreadable poll is retried", async () => {
    const f = fake(["server down", [row("build", CheckBucket.Pass)]]);
    const r = await ciWait(OPTS, f.deps);
    expect(r.green).toBe(true);
    expect(f.notes[0]).toContain("server down");
  });

  test("times out with exit 124 and names what was unfinished", async () => {
    const f = fake([[row("build", CheckBucket.Pass), row("slow", CheckBucket.Pending)]]);
    const r = await ciWait({ ...OPTS, timeoutMs: 100 }, f.deps);
    expect(r.timedOut).toBe(true);
    expect(r.unfinished).toEqual(["slow"]);
    expect(exitCodeOf(r)).toBe(124);
  });

  test("a PR with no checks for the grace period is not green", async () => {
    const f = fake([[]]);
    const r = await ciWait({ ...OPTS, timeoutMs: 10 * 60_000, intervalMs: 30_000 }, f.deps);
    expect(r.noChecks).toBe(true);
    expect(r.green).toBe(false);
  });

  test("skipped checks neither wait nor fail", async () => {
    const f = fake([[row("a", CheckBucket.Pass), row("b", CheckBucket.Skipping)]]);
    expect((await ciWait(OPTS, f.deps)).green).toBe(true);
  });
});
