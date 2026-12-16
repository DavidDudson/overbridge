import { describe, expect, test } from "bun:test";
import type { JobRecord } from "../src/history";
import { bounded, TIMED_OUT_CODE } from "../src/bounded";
import { historyReport } from "../src/history-cli";
import { type JobDeps, JOB_WS, jobHistoryStore, outcomeOf, recordRun, skippedPass, timedPass } from "../src/job-record";
import { countChild, countGh, countGhCmd, jobOfCommand, markJobFailed, startMeter } from "../src/job-meter";
import { jobLines, jobRecords, jobRows } from "../src/job-stats";

const rec = (job: string, ms: number, outcome: JobRecord["outcome"] = "ok"): JobRecord => ({ kind: "job", at: 1, job, ms, outcome });

describe("jobRows", () => {
  test("folds per job, most time first, skips counted apart from runs", () => {
    const rows = jobRows([rec("reap", 100), rec("reap", 300, "timeout"), rec("reap", 0, "skipped"), rec("usage", 50), rec("usage", 70, "error")], 1000);

    expect(rows.map((r) => r.job)).toEqual(["reap", "usage"]);
    expect(rows[0]).toMatchObject({ runs: 2, maxMs: 300, totalMs: 400, timeouts: 1, skipped: 1, busy: 0.4 });
    expect(rows[1]).toMatchObject({ runs: 2, errors: 1, skipped: 0 });
  });

  test("percentiles, busy share clamp and no window", () => {
    const runs = [10, 20, 30, 40, 100].map((ms) => rec("reap", ms));

    expect(jobRows(runs)[0]).toMatchObject({ p50Ms: 30, p95Ms: 100, maxMs: 100 });
    expect(jobRows(runs)[0]!.busy).toBeUndefined();
    expect(jobRows(runs, 0)[0]!.busy).toBeUndefined();
    expect(jobRows(runs, 100)[0]!.busy).toBe(1);
  });

  test("a job that only skipped has no runs and no busy time", () => {
    expect(jobRows([rec("reap", 0, "skipped")])[0]).toMatchObject({ runs: 0, p95Ms: 0, maxMs: 0, totalMs: 0, skipped: 1 });
  });

  test("text says when nothing is recorded", () => {
    expect(jobLines([])[0]).toContain("no job runs");
    expect(jobLines(jobRows([rec("reap", 1500)])).join("\n")).toContain("1.5s");
  });

  test("jobRecords keeps job records only", () => {
    expect(jobRecords([rec("reap", 1), { kind: "hook", at: 1, hook: "guard", event: "", ms: 1, boot: 0, stages: {}, outcome: "ok" }])).toHaveLength(1);
  });
});

describe("job cost", () => {
  test("rows sum cpu, children and gh calls; old records count as zero", () => {
    const row = jobRows([{ ...rec("watch", 10), cpuMs: 40, children: 2, gh: 3 }, { ...rec("watch", 10), cpuMs: 10, gh: 1 }, rec("watch", 10)])[0]!;

    expect(row).toMatchObject({ cpuMs: 50, children: 2, gh: 4 });
    expect(jobLines([row]).join("\n")).toMatch(/watch\s+ts\s+3\s+\S+\s+\S+\s+\S+\s+\S+\s+\S+\s+0\s+0\s+0\s+50ms\s+2\s+4/);
    expect(jobLines([row])[0]).toContain("children");
  });

  test("periodic child commands map to a job name, other commands to none", () => {
    expect(jobOfCommand("watch", ["tick"])).toBe("watch-tick");
    expect(jobOfCommand("top", ["sweep"])).toBe("sweep");
    expect(jobOfCommand("top", ["refresh", "--ws", "a"])).toBe("top-refresh");
    expect(jobOfCommand("top", ["--ws", "demo", "refresh"])).toBe("top-refresh");
    expect(jobOfCommand("top", ["--force", "sweep"])).toBe("sweep");
    expect(jobOfCommand("top", ["--ws", "refresh"])).toBeUndefined();
    expect(jobOfCommand("decorators", ["run", "oli", "--token", "t"])).toBe("decorators");
    expect(jobOfCommand("decorators", ["ls"])).toBeUndefined();
    expect(jobOfCommand("decorators", ["refresh"])).toBeUndefined();
    expect(jobOfCommand("top", ["press", "refresh"])).toBeUndefined();
    expect(jobOfCommand("silence", ["refresh"])).toBe("mention-scan");

    for (const [sub, job] of [["prs", "prs-refresh"], ["reviews", "reviews-refresh"], ["worklist", "worklist-refresh"]] as const) expect(jobOfCommand(sub, ["refresh"])).toBe(job);

    expect(jobOfCommand("watch", ["status"])).toBeUndefined();
    expect(jobOfCommand("prs", ["act"])).toBeUndefined();
    expect(jobOfCommand(undefined, [])).toBeUndefined();
  });

  test("the meter counts what happened between start and stop", () => {
    const stop = startMeter();

    countChild();
    countGh();
    countGh();

    expect(stop()).toMatchObject({ children: 1, gh: 2 });
    expect(stop().cpuMs).toBeGreaterThanOrEqual(0);
  });

  test("bounded counts a child and a spawn counts only gh commands", async () => {
    const stop = startMeter();

    await bounded({ pid: 1, exited: Promise.resolve(0) }, 1000, { after: () => () => {}, now: Date.now, signal: () => {} });
    countGhCmd(["gh", "pr", "list"]);
    countGhCmd(["git", "status"]);
    countGhCmd([]);

    expect(stop()).toMatchObject({ children: 1, gh: 1 });
  });

  test("a throwing pass still records its cost", async () => {
    const out: JobRecord[] = [];
    const deps: JobDeps = { now: Date.now, append: (r) => out.push(r) };

    await expect(timedPass("reap", async () => (countGh(), Promise.reject(new Error("x"))), deps)).rejects.toThrow("x");
    expect(out[0]).toMatchObject({ outcome: "error", gh: 1 });
  });

  test("recordRun and timedPass carry the cost", async () => {
    const out: JobRecord[] = [];
    const deps: JobDeps = { now: Date.now, append: (r) => out.push(r) };

    recordRun("usage", 5, true, deps, { cpuMs: 7, children: 1, gh: 0 });
    await timedPass("reap", async () => (countGh(), 0), deps);

    expect(out[0]).toMatchObject({ cpuMs: 7, children: 1, gh: 0 });
    expect(out[1]).toMatchObject({ job: "reap", gh: 1 });
  });
});

describe("timedPass", () => {
  const fake = () => {
    const out: JobRecord[] = [];
    let t = 1000;
    const deps: JobDeps = { now: () => (t += 10), append: (r) => out.push(r) };

    return { out, deps };
  };

  test("a pass that marks itself failed records an error on exit 0, and the next one is ok", async () => {
    const { out, deps } = fake();

    await timedPass("prs-refresh", async () => (markJobFailed(), 0), deps);
    await timedPass("prs-refresh", async () => 0, deps);

    expect(out.map((r) => [r.outcome, r.exit])).toEqual([["error", 0], ["ok", 0]]);
  });

  test("records the outcome from the exit code", async () => {
    const { out, deps } = fake();

    expect(await timedPass("reap", async () => TIMED_OUT_CODE, deps)).toBe(TIMED_OUT_CODE);
    expect(out[0]).toMatchObject({ job: "reap", outcome: "timeout", exit: TIMED_OUT_CODE });
    expect(outcomeOf(0)).toBe("ok");
    expect(outcomeOf(2)).toBe("error");
  });

  test("a throw is recorded and rethrown", async () => {
    const { out, deps } = fake();

    await expect(timedPass("usage", async () => Promise.reject(new Error("boom")), deps)).rejects.toThrow("boom");
    expect(out[0]).toMatchObject({ job: "usage", outcome: "error" });
  });

  test("a failing store never breaks the pass", async () => {
    const deps: JobDeps = { now: Date.now, append: () => { throw new Error("disk full"); } };

    expect(await timedPass("reap", async () => 0, deps)).toBe(0);
    expect(() => skippedPass("reap", deps)).not.toThrow();
  });

  test("recordRun records ok and error runs", () => {
    const { out, deps } = fake();

    recordRun("usage", 12, true, deps);
    recordRun("reap", 5, false, deps);
    expect(out).toMatchObject([{ job: "usage", ms: 12, outcome: "ok" }, { job: "reap", ms: 5, outcome: "error" }]);
  });

  test("a skipped tick records zero time", () => {
    const { out, deps } = fake();

    skippedPass("reclaim", deps);
    expect(out[0]).toMatchObject({ job: "reclaim", ms: 0, outcome: "skipped" });
  });
});

describe("jobRows by implementation", () => {
  test("a record with no impl is ts and the rust one is its own row", () => {
    const rust = (job: string, ms: number): JobRecord => ({ ...rec(job, ms), impl: "rust", cpuMs: 7 });
    const rows = jobRows([rec("usage", 100), { ...rec("usage", 300), impl: "ts" }, rust("usage", 40), rust("usage", 60), rust("reclaim", 5)]);

    expect(rows.map((r) => [r.job, r.impl, r.runs, r.totalMs, r.cpuMs])).toEqual([
      ["usage", "ts", 2, 400, 0],
      ["usage", "rust", 2, 100, 14],
      ["reclaim", "rust", 1, 5, 7],
    ]);
    expect(jobLines(rows).join("\n")).toMatch(/usage\s+rust\s+2/);
  });
});

describe("history --by jobs", () => {
  test("reads the job store through the window and json", () => {
    const now = Date.now();
    const store = jobHistoryStore();

    store.append(JOB_WS, { kind: "job", at: now - 10 * 3_600_000, ms: 9000, outcome: "ok", job: "old" });
    store.append(JOB_WS, { kind: "job", at: now - 1000, ms: 200, outcome: "timeout", job: "reap" });
    store.append(JOB_WS, { kind: "job", at: now - 500, ms: 0, outcome: "skipped", job: "reap" });
    store.append(JOB_WS, { kind: "job", at: now - 400, ms: 30, outcome: "ok", job: "reap", impl: "rust" });

    const run = (json: boolean) => historyReport({ by: "jobs", idle: false, json, windowMs: 3_600_000 }, store, {}, now);
    const rows = JSON.parse(run(true));

    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({ job: "reap", impl: "ts", runs: 1, timeouts: 1, skipped: 1, totalMs: 200 });
    expect(rows[1]).toMatchObject({ job: "reap", impl: "rust", runs: 1, totalMs: 30 });
    expect(rows[0].busy).toBeCloseTo(200 / 3_600_000);
    expect(run(false)).toContain("reap");
    expect(run(false)).not.toContain("old");
  });
});
