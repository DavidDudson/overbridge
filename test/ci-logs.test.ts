import { describe, expect, test } from "bun:test";
import { cleanLine, fetchLogs, type GhResult, type LogsDeps, type LogStore, parseFailedLog, renderSections, type Section } from "../src/ci-logs";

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

describe("fetchLogs", () => {
  /** The log cache in memory: the process boundary here is the filesystem, which the Rust store tests cover. */
  const memStore = (): LogStore & { size: () => number } => {
    const kept = new Map<string, Section[]>();

    return { read: (key) => kept.get(key), write: (key, sections) => void kept.set(key, sections), size: () => kept.size };
  };

  const make = (answers: (args: string[]) => GhResult, extra: Partial<LogsDeps> = {}) => {
    const calls: string[][] = [];
    const limited: string[] = [];
    const store = memStore();

    const deps: LogsDeps = {
      gh: async (a) => (calls.push(a), answers(a)),
      store,
      paused: () => undefined,
      onLimited: (t) => void limited.push(t),
      ...extra,
    };

    return { deps, calls, limited, store };
  };

  const ok = (stdout: string): GhResult => ({ ok: true, stdout, stderr: "" });

  test("a failed job is read once, then served from the cache", async () => {
    const { deps, calls, store } = make(() => ok(FIXTURE));
    const first = await fetchLogs({ slug: "o/r", job: "5" }, deps);
    const second = await fetchLogs({ slug: "o/r", job: "5" }, deps);

    expect(first).toMatchObject({ ok: true, cached: false });
    expect(second).toMatchObject({ ok: true, cached: true });
    expect(calls).toHaveLength(1);
    expect(calls[0]).toEqual(["run", "view", "--job", "5", "-R", "o/r", "--log-failed"]);
    expect(store.size()).toBe(1);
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
    const { deps, store } = make((a) => (a.includes("--json") ? ok(JSON.stringify({ status: "in_progress", conclusion: "", attempt: 1 })) : ok(FIXTURE)));
    expect(await fetchLogs({ slug: "o/r", run: "9" }, deps)).toMatchObject({ ok: true, live: true });
    expect(store.size()).toBe(0);
  });

  test("an empty log is not cached, so it is read again", async () => {
    const { deps, calls, store } = make(() => ok(""));
    await fetchLogs({ slug: "o/r", job: "5" }, deps);
    await fetchLogs({ slug: "o/r", job: "5" }, deps);
    expect(calls).toHaveLength(2);
    expect(store.size()).toBe(0);
  });

  test("a reply that is not JSON is a miss", async () => {
    const { deps } = make(() => ok("nope"));
    expect(await fetchLogs({ slug: "o/r", run: "9" }, deps)).toMatchObject({ ok: false });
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
    const { deps, limited, store } = make(() => ({ ok: false, stdout: "", stderr: "API rate limit exceeded for user" }));
    expect(await fetchLogs({ slug: "o/r", job: "5" }, deps)).toMatchObject({ ok: false, paused: true });
    expect(limited).toHaveLength(1);
    expect(store.size()).toBe(0);
  });

  test("another failure is a reason, not a pause", async () => {
    const { deps, limited } = make(() => ({ ok: false, stdout: "", stderr: "log not found" }));
    expect(await fetchLogs({ slug: "o/r", job: "5" }, deps)).toEqual({ ok: false, reason: "log not found" });
    expect(limited).toHaveLength(0);
  });
});
