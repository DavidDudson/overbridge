import { describe, expect, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bumpRerunCount, ciRerunMain, readCheckRows, readRerunCounts, rerunRow, type Runner } from "../src/ci-rerun-run";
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

    expect(await ciRerunMain(target, "test", meta, (t) => void out.push(t), { gh: r.run, settle: { tries: 1, ms: 0 } })).toBe(0);
    expect(await ciRerunMain(target, "test", meta, (t) => void out.push(t), { gh: r.run, settle: { tries: 1, ms: 0 } })).toBe(0);
    expect(await ciRerunMain(target, "test", meta, (t) => void out.push(t), { gh: r.run, settle: { tries: 1, ms: 0 } })).toBe(1);
    expect(JSON.parse(out[2]!).reason).toContain("already had 2 reruns");
    expect(r.calls.filter((c) => c[2] === "rerun")).toHaveLength(2);
  });

  test("a check that did not fail is refused", async () => {
    const meta = mkdtempSync(join(tmpdir(), "ci-"));
    const out: string[] = [];
    const r = runner([{ ...failed, bucket: CheckBucket.Pass }]);
    expect(await ciRerunMain(target, "test", meta, (t) => void out.push(t), { gh: r.run, settle: { tries: 1, ms: 0 } })).toBe(1);
    expect(JSON.parse(out[0]!).reason).toContain("no failed check");
  });
});

describe("readCheckRows without the server", () => {
  const pass: CheckRow = { ...failed, state: "SUCCESS", bucket: CheckBucket.Pass };
  const A = "a".repeat(40);
  const B = "b".repeat(40);

  const gh = (remote: string | undefined): Runner => (cmd) => {
    if (cmd[2] === "checks") return { ok: true, code: 0, stdout: JSON.stringify([pass]), stderr: "" };

    return remote === undefined ? { ok: false, code: 1, stdout: "", stderr: "boom" } : { ok: true, code: 0, stdout: `${remote}\n`, stderr: "" };
  };

  const withoutServer = async <T>(f: () => Promise<T>): Promise<T> => {
    const old = process.env.OVERBRIDGE_NO_SERVER;
    process.env.OVERBRIDGE_NO_SERVER = "1";

    try {
      return await f();
    } finally {
      if (old === undefined) delete process.env.OVERBRIDGE_NO_SERVER;
      else process.env.OVERBRIDGE_NO_SERVER = old;
    }
  };

  const target = { slug: "o/r", pr: 7, dir: "/wt", head: B };

  test("a PR still on another commit stays pending", async () => {
    const read = await withoutServer(() => readCheckRows(target, gh(A)));
    expect("rows" in read && read.rows.map((r) => r.bucket)).toEqual([CheckBucket.Pass, CheckBucket.Pending]);
  });

  test("a matching head settles normally, and an unreadable one is an error", async () => {
    expect(await withoutServer(() => readCheckRows(target, gh(B)))).toEqual({ rows: [pass] });
    expect("error" in (await withoutServer(() => readCheckRows(target, gh(undefined))))).toBe(true);
  });
});
