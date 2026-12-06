import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cleanLine, fetchLogs, fileStore, type GhResult, type LogsDeps, parseFailedLog, parseLogsRequest, renderSections, type Section } from "../src/ci-logs";
import { ciLogs, type CiLogsDeps } from "../src/ci-logs-run";
import type { CheckRow } from "../src/pr-checks";

const esc = String.fromCharCode(27);
const stamp = (t: string) => "2024-05-01T10:00:00.1234567Z " + t;

const FIXTURE = [
  "Build\tSet up job\t" + stamp("Current runner version"),
  "Build\tTest\t" + stamp("##[group]Run bun test"),
  "Build\tTest\t" + stamp(esc + "[31mFAIL" + esc + "[0m src/a.test.ts"),
  "Build\tTest\t" + stamp("retrying"),
  "Build\tTest\t" + stamp("retrying"),
  "Build\tTest\t" + stamp("##[error]Process completed with exit code 1."),
  "Build\tTest\t" + stamp("##[endgroup]"),
  "Lint\tRun lint\t" + stamp("bad.ts:1 no-unused"),
].join("\n");

describe("trimmer", () => {
  test("strips ansi, timestamps and command markers", () => {
    expect(cleanLine(stamp(esc + "[1mhello" + esc + "[0m"))).toBe("hello");
    expect(cleanLine(stamp("##[error]boom"))).toBe("error: boom");
    expect(cleanLine(stamp("##[group]Run x"))).toBeUndefined();
  });

  test("groups by job and step, collapses repeats", () => {
    const s = parseFailedLog(FIXTURE);
    expect(s.map((x) => [x.job, x.step])).toEqual([["Build", "Set up job"], ["Build", "Test"], ["Lint", "Run lint"]]);
    expect(s[1]!.lines).toEqual(["FAIL src/a.test.ts", "retrying (x2)", "error: Process completed with exit code 1."]);
  });

  test("keeps only the last lines and says so", () => {
    const raw = Array.from({ length: 100 }, (_, i) => "J\tS\tline " + i).join("\n");
    const out = renderSections(parseFailedLog(raw), { tail: 3 });
    expect(out).toContain("last 3 of 100 lines");
    expect(out).toContain("line 99");
    expect(out).not.toContain("line 96");
  });

  test("hints a rerun by check name for a PR, by run otherwise", () => {
    const s = parseFailedLog("Build\tTest\tx");
    expect(renderSections(s, { tail: 5, pr: 7, checkOf: () => "ci / Build" })).toContain('overbridge ci rerun --pr 7 --check "ci / Build"');
    expect(renderSections([{ job: "", step: "", lines: ["x"], total: 1 }], { tail: 5, run: "9" })).toContain("gh run rerun 9 --failed");
  });

  test("a line with no tabs joins the section before it", () => {
    expect(parseFailedLog("J\tS\ta\nb")[0]!.lines).toEqual(["a", "b"]);
  });
});

describe("request check", () => {
  const body = (o: Record<string, string>) => parseLogsRequest(JSON.stringify(o));

  test("wants a slug and exactly one numeric id", () => {
    expect(body({ slug: "a/b", job: "12" })).toEqual({ request: { slug: "a/b", job: "12" } });
    expect(body({ slug: "a/b", run: "3" })).toEqual({ request: { slug: "a/b", run: "3" } });
    expect("problem" in body({ slug: "a/b" })).toBe(true);
    expect("problem" in body({ slug: "a/b", job: "1", run: "2" })).toBe(true);
    expect("problem" in body({ slug: "a b", job: "1" })).toBe(true);
    expect("problem" in body({ slug: "a/b", run: "1; rm" })).toBe(true);
    expect(parseLogsRequest("nope")).toEqual({ problem: "body must be a JSON request" });
  });
});

describe("fetchLogs", () => {
  let dir: string;

  beforeEach(() => void (dir = mkdtempSync(join(tmpdir(), "ci-logs-"))));
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  const make = (answers: (args: string[]) => GhResult, extra: Partial<LogsDeps> = {}) => {
    const calls: string[][] = [];
    const limited: string[] = [];

    const deps: LogsDeps = {
      gh: async (a) => (calls.push(a), answers(a)),
      store: fileStore(dir),
      paused: () => undefined,
      onLimited: (t) => void limited.push(t),
      ...extra,
    };

    return { deps, calls, limited };
  };

  const ok = (stdout: string): GhResult => ({ ok: true, stdout, stderr: "" });

  test("a failed job is read once, then served from the cache", async () => {
    const { deps, calls } = make(() => ok(FIXTURE));
    const first = await fetchLogs({ slug: "o/r", job: "5" }, deps);
    const second = await fetchLogs({ slug: "o/r", job: "5" }, deps);

    expect(first).toMatchObject({ ok: true, cached: false });
    expect(second).toMatchObject({ ok: true, cached: true });
    expect(calls).toHaveLength(1);
    expect(calls[0]).toEqual(["run", "view", "--job", "5", "-R", "o/r", "--log-failed"]);
    expect(readdirSync(dir)).toHaveLength(1);
  });

  test("a complete run is cached by attempt, so a rerun is read again", async () => {
    let attempt = 1;
    const { deps, calls } = make((a) => (a.includes("--json") ? ok(JSON.stringify({ status: "completed", conclusion: "failure", attempt })) : ok(FIXTURE)));
    await fetchLogs({ slug: "o/r", run: "9" }, deps);
    const again = await fetchLogs({ slug: "o/r", run: "9" }, deps);
    expect(again).toMatchObject({ cached: true, conclusion: "failure" });
    expect(calls.filter((c) => c.includes("--log-failed"))).toHaveLength(1);
    attempt = 2;
    expect(await fetchLogs({ slug: "o/r", run: "9" }, deps)).toMatchObject({ cached: false });
    expect(calls.filter((c) => c.includes("--log-failed"))).toHaveLength(2);
  });

  test("a run still going is live and never stored", async () => {
    const { deps } = make((a) => (a.includes("--json") ? ok(JSON.stringify({ status: "in_progress", conclusion: "", attempt: 1 })) : ok(FIXTURE)));
    expect(await fetchLogs({ slug: "o/r", run: "9" }, deps)).toMatchObject({ ok: true, live: true });
    expect(readdirSync(dir)).toHaveLength(0);
  });

  test("an empty log is not cached, so it is read again", async () => {
    const { deps, calls } = make(() => ok(""));
    await fetchLogs({ slug: "o/r", job: "5" }, deps);
    await fetchLogs({ slug: "o/r", job: "5" }, deps);
    expect(calls).toHaveLength(2);
    expect(readdirSync(dir)).toHaveLength(0);
  });

  test("a reply that is not JSON, and a bad cache file, are misses", async () => {
    const { deps } = make(() => ok("nope"));
    expect(await fetchLogs({ slug: "o/r", run: "9" }, deps)).toMatchObject({ ok: false });
    writeFileSync(join(dir, "o_r_job-5.json"), JSON.stringify({ v: 1, sections: [{ job: 1 }] }));
    expect(fileStore(dir).read("o/r/job-5")).toEqual([]);
    writeFileSync(join(dir, "o_r_job-6.json"), "{");
    expect(fileStore(dir).read("o/r/job-6")).toBeUndefined();
  });

  test("a pause makes no gh call, but the cache still answers", async () => {
    const { deps, calls } = make(() => ok(FIXTURE));
    await fetchLogs({ slug: "o/r", job: "5" }, deps);
    const paused = { ...deps, paused: () => "paused until 12:00" };
    expect(await fetchLogs({ slug: "o/r", job: "5" }, paused)).toMatchObject({ ok: true, cached: true });
    expect(await fetchLogs({ slug: "o/r", job: "6" }, paused)).toEqual({ ok: false, reason: "paused until 12:00", paused: true });
    expect(await fetchLogs({ slug: "o/r", run: "6" }, paused)).toMatchObject({ ok: false, paused: true });
    expect(calls).toHaveLength(1);
  });

  test("a rate-limit failure is reported to the gate and not cached", async () => {
    const { deps, limited } = make(() => ({ ok: false, stdout: "", stderr: "API rate limit exceeded for user" }));
    expect(await fetchLogs({ slug: "o/r", job: "5" }, deps)).toMatchObject({ ok: false, paused: true });
    expect(limited).toHaveLength(1);
    expect(readdirSync(dir)).toHaveLength(0);
  });

  test("another failure is a reason, not a pause", async () => {
    const { deps, limited } = make(() => ({ ok: false, stdout: "", stderr: "log not found" }));
    expect(await fetchLogs({ slug: "o/r", job: "5" }, deps)).toEqual({ ok: false, reason: "log not found" });
    expect(limited).toHaveLength(0);
  });
});

describe("ci logs command", () => {
  const row = (name: string, bucket: CheckRow["bucket"], link: string): CheckRow => ({ name, state: bucket, bucket, link });
  const sections: Section[] = [{ job: "Build", step: "Test", lines: ["FAIL"], total: 1 }];

  const run = async (rows: CheckRow[], extra: Partial<CiLogsDeps> = {}, args: Partial<Parameters<typeof ciLogs>[0]> = {}) => {
    const requests: unknown[] = [];
    let text = "";

    const code = await ciLogs(
      { target: { slug: "o/r", pr: 7, dir: "/x" }, slug: "o/r", tail: 10, ...args },
      { rows: async () => ({ rows }), fetch: async (q) => (requests.push(q), { ok: true, sections, cached: false, live: false }), out: (t) => void (text += t), ...extra },
    );

    return { code, requests, text };
  };

  test("reads each failed Actions job once and skips the rest", async () => {
    const link = "https://github.com/o/r/actions/runs/11/job/22";
    const r = await run([row("Build", "fail", link), row("Build again", "fail", link), row("Lint", "pass", "https://github.com/o/r/actions/runs/11/job/23"), row("ext", "fail", "https://ci.example/1")]);
    expect(r.requests).toEqual([{ slug: "o/r", job: "22" }]);
    expect(r.text).toContain("check 'Build' [fetched]");
    expect(r.text).toContain("overbridge ci rerun --pr 7 --check \"Build\"");
    expect(r.text).toContain("check 'ext' has no GitHub Actions job");
    expect(r.code).toBe(0);
  });

  test("a cancelled check counts as failed", async () => {
    const r = await run([row("Build", "cancel", "https://github.com/o/r/actions/runs/11/job/22")]);
    expect(r.requests).toEqual([{ slug: "o/r", job: "22" }]);
  });

  test("caps the jobs read and says how many more", async () => {
    const rows = Array.from({ length: 7 }, (_, i) => row("c" + i, "fail", "https://github.com/o/r/actions/runs/11/job/" + (100 + i)));
    const r = await run(rows);
    expect(r.requests).toHaveLength(5);
    expect(r.text).toContain("2 more failed checks not shown");
  });

  test("says so when nothing failed, and when checks are still running", async () => {
    expect((await run([row("a", "pass", "")])).text).toBe("no failed checks\n");
    expect((await run([row("a", "pending", "")])).text).toContain("still running");
  });

  test("a failed read exits 1 with the reason", async () => {
    const r = await run([row("Build", "fail", "https://github.com/o/r/actions/runs/11/job/22")], { fetch: async () => ({ ok: false, reason: "limit", paused: true }) });
    expect(r.code).toBe(1);
    expect(r.text).toContain("rate limited, limit");
    expect((await run([], { rows: async () => ({ error: "boom" }) })).code).toBe(1);
  });

  test("--run reads that run with the run rerun hint", async () => {
    const r = await run([], {}, { run: "33", target: undefined });
    expect(r.requests).toEqual([{ slug: "o/r", run: "33" }]);
    expect(r.text).toContain("gh run rerun 33 --failed");
  });
});
