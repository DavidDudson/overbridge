import { describe, expect, test } from "bun:test";
import type { JobRecord } from "../src/history";
import { TIMED_OUT_CODE } from "../src/bounded";
import { historyReport } from "../src/history-cli";
import { type JobDeps, JOB_WS, jobHistoryStore, outcomeOf, singleFlight, skippedPass, timedPass } from "../src/job-record";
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

describe("timedPass", () => {
  const fake = () => {
    const out: JobRecord[] = [];
    let t = 1000;
    const deps: JobDeps = { now: () => (t += 10), append: (r) => out.push(r) };

    return { out, deps };
  };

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

  test("a skipped tick records zero time", () => {
    const { out, deps } = fake();

    skippedPass("reclaim", deps);
    expect(out[0]).toMatchObject({ job: "reclaim", ms: 0, outcome: "skipped" });
  });
});

describe("singleFlight", () => {
  test("a tick while the last pass runs is skipped, and the next one runs", async () => {
    const out: JobRecord[] = [];
    const deps: JobDeps = { now: Date.now, append: (r) => out.push(r) };
    let release: (code: number) => void = () => undefined;
    const pass = singleFlight("reap", () => new Promise<number>((resolve) => (release = resolve)), deps);

    const first = pass();

    expect(await pass()).toBeUndefined();
    release(0);
    expect(await first).toBe(0);
    expect(out.map((r) => r.outcome)).toEqual(["skipped", "ok"]);

    const again = pass();

    release(3);
    expect(await again).toBe(3);
    expect(out.at(-1)).toMatchObject({ outcome: "error", exit: 3 });
  });

  test("a throw frees the flag", async () => {
    const deps: JobDeps = { now: Date.now, append: () => undefined };
    let fail = true;
    const pass = singleFlight("usage", async () => (fail ? Promise.reject(new Error("x")) : 0), deps);

    await expect(pass()).rejects.toThrow("x");
    fail = false;
    expect(await pass()).toBe(0);
  });
});

describe("history --by jobs", () => {
  test("reads the job store through the window and json", () => {
    const now = Date.now();
    const store = jobHistoryStore();

    store.append(JOB_WS, { kind: "job", at: now - 10 * 3_600_000, ms: 9000, outcome: "ok", job: "old" });
    store.append(JOB_WS, { kind: "job", at: now - 1000, ms: 200, outcome: "timeout", job: "reap" });
    store.append(JOB_WS, { kind: "job", at: now - 500, ms: 0, outcome: "skipped", job: "reap" });

    const run = (json: boolean) => historyReport({ by: "jobs", idle: false, json, windowMs: 3_600_000 }, store, {}, now);
    const rows = JSON.parse(run(true));

    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ job: "reap", runs: 1, timeouts: 1, skipped: 1, totalMs: 200 });
    expect(rows[0].busy).toBeCloseTo(200 / 3_600_000);
    expect(run(false)).toContain("reap");
    expect(run(false)).not.toContain("old");
  });
});
