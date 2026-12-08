import { describe, expect, test } from "bun:test";
import type { JobRecord } from "../src/history";
import { type JobDeps, outcomeOf, skippedPass, timedPass } from "../src/job-record";
import { jobLines, jobRecords, jobRows } from "../src/job-stats";

const rec = (job: string, ms: number, outcome: JobRecord["outcome"] = "ok"): JobRecord => ({ kind: "job", at: 1, job, ms, outcome });

describe("jobRows", () => {
  test("folds per job, most time first, skips counted apart from runs", () => {
    const rows = jobRows([rec("reap", 100), rec("reap", 300, "timeout"), rec("reap", 0, "skipped"), rec("usage", 50), rec("usage", 70, "error")], 1000);

    expect(rows.map((r) => r.job)).toEqual(["reap", "usage"]);
    expect(rows[0]).toMatchObject({ runs: 2, max: 300, totalMs: 400, timeouts: 1, skipped: 1, busy: 0.4 });
    expect(rows[1]).toMatchObject({ runs: 2, errors: 1, skipped: 0 });
  });

  test("a job that only skipped has no runs and no busy time", () => {
    expect(jobRows([rec("reap", 0, "skipped")])[0]).toMatchObject({ runs: 0, p95: 0, max: 0, totalMs: 0, skipped: 1 });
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

    expect(await timedPass("reap", async () => 124, deps)).toBe(124);
    expect(out[0]).toMatchObject({ job: "reap", outcome: "timeout", exit: 124 });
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
