import { describe, expect, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bumpRerunCount, ciRerunMain, readRerunCounts, rerunRow, type Runner } from "../src/ci-wait-run";
import { CheckBucket, type CheckRow } from "../src/pr-checks";

const JOB = "https://github.com/o/r/actions/runs/11/job/22";
const failed: CheckRow = { name: "test", state: "FAILURE", bucket: CheckBucket.Fail, link: JOB };

/** A runner that records its calls and answers `gh pr checks` with `rows`. */
function runner(rows: CheckRow[]) {
  const calls: string[][] = [];

  const run: Runner = (cmd) => {
    calls.push(cmd);
    const out = cmd[2] === "checks" ? JSON.stringify(rows) : "";

    return { ok: true, code: 0, stdout: out, stderr: "" };
  };

  return { run, calls };
}

describe("rerun budget file", () => {
  test("counts reruns per key and survives a missing file", () => {
    const dir = mkdtempSync(join(tmpdir(), "ci-"));
    expect(readRerunCounts(dir)).toEqual({});
    bumpRerunCount(dir, "k");
    bumpRerunCount(dir, "k");
    bumpRerunCount(dir, "j");
    expect(readRerunCounts(dir)).toEqual({ k: 2, j: 1 });
  });
});

describe("rerunRow", () => {
  test("reruns the job when the link names one, else the run's failed jobs", () => {
    const r = runner([]);
    expect(rerunRow(failed, r.run, "/wt")).toBe(true);
    expect(rerunRow({ ...failed, link: "https://github.com/o/r/actions/runs/11" }, r.run, "/wt")).toBe(true);
    expect(r.calls).toEqual([
      ["gh", "run", "rerun", "--job", "22"],
      ["gh", "run", "rerun", "11", "--failed"],
    ]);
  });

  test("a commit status has nothing to rerun", () => {
    const r = runner([]);
    expect(rerunRow({ ...failed, link: "https://policy/x" }, r.run, "/wt")).toBe(false);
    expect(r.calls).toEqual([]);
  });
});

describe("ci rerun", () => {
  const target = { slug: "o/r", pr: 7, dir: "/wt" };

  test("reruns a failed check once and spends budget; refuses at the cap", async () => {
    const meta = mkdtempSync(join(tmpdir(), "ci-"));
    const r = runner([failed]);
    const out: string[] = [];

    expect(await ciRerunMain(target, "test", meta, (t) => void out.push(t), r.run, { tries: 1, ms: 0 })).toBe(0);
    expect(await ciRerunMain(target, "test", meta, (t) => void out.push(t), r.run, { tries: 1, ms: 0 })).toBe(0);
    expect(await ciRerunMain(target, "test", meta, (t) => void out.push(t), r.run, { tries: 1, ms: 0 })).toBe(1);
    expect(JSON.parse(out[2]!).reason).toContain("already had 2 reruns");
    expect(r.calls.filter((c) => c[2] === "rerun")).toHaveLength(2);
  });

  test("a check that did not fail is refused", async () => {
    const meta = mkdtempSync(join(tmpdir(), "ci-"));
    const out: string[] = [];
    const r = runner([{ ...failed, bucket: CheckBucket.Pass }]);
    expect(await ciRerunMain(target, "test", meta, (t) => void out.push(t), r.run, { tries: 1, ms: 0 })).toBe(1);
    expect(JSON.parse(out[0]!).reason).toContain("no failed check");
  });
});
