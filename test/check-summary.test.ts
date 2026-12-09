import { describe, expect, test } from "bun:test";
import { checkChanged, parseProjectList, type StepResult } from "../src/check-changed";
import { buildSummary, Cache, FAILURE_FILES, failuresByFile, nxRerun, Outcome, outcomeOfExit, parseNxRun } from "../src/check-summary";

const PASS_ALL = `> nx run a:lint  [local cache]
all good

> nx run a:test
ok

 NX   Successfully ran targets lint, test for 1 project
`;

const MIXED = `> nx run a:lint  [existing outputs match the cache, left as is]
fine

> nx run b:typecheck
src/foo.ts:10:5 - error TS2322: Type 'x' is not assignable
  extra detail
src/foo.ts:12:1 - error TS1005: ';' expected
src/bar.ts:3:3 - error TS2304: Cannot find name 'y'

> nx run b:test
 FAIL  src/baz.spec.ts
  expected 1 to be 2

 NX   Running targets failed

   Failed tasks:

   - b:typecheck
   - b:test
`;

describe("parseNxRun", () => {
  test("all pass: cache from the header note, no failures", () => {
    const run = parseNxRun(PASS_ALL);
    expect(run.rows).toEqual([
      { project: "a", target: "lint", outcome: Outcome.Pass, cache: Cache.Hit },
      { project: "a", target: "test", outcome: Outcome.Pass, cache: Cache.Miss },
    ]);
    expect(failuresByFile(run)).toEqual([]);
  });

  test("mixed: failed tasks come from the failed list, failures group by file", () => {
    const run = parseNxRun(MIXED);
    expect(run.rows.map((r) => [r.project, r.target, r.outcome])).toEqual([
      ["a", "lint", "pass"],
      ["b", "typecheck", "fail"],
      ["b", "test", "fail"],
    ]);
    const failures = failuresByFile(run);
    expect(failures.map((f) => f.file)).toEqual(["src/foo.ts", "src/bar.ts", "src/baz.spec.ts"]);
    expect(failures[0]?.lines).toHaveLength(3);
  });

  test("a task with no file reference lands under its name", () => {
    const run = parseNxRun("> nx run c:build\nboom\nbang\n\n   Failed tasks:\n\n   - c:build\n");
    expect(failuresByFile(run)).toEqual([{ file: "c:build", lines: ["boom", "bang"] }]);
  });
});

describe("failure grouping edges", () => {
  test("eslint-style output attaches its lines to the bare path", () => {
    const run = parseNxRun("> nx run a:lint\n/abs/src/a.ts\n  3:1  error  no-x\n  4:2  error  no-y\n\n   Failed tasks:\n\n   - a:lint\n");
    expect(failuresByFile(run)).toEqual([{ file: "abs/src/a.ts", lines: ["  3:1  error  no-x", "  4:2  error  no-y"] }]);
  });

  test("more failing files than the cap are summarised", () => {
    const failures = Array.from({ length: FAILURE_FILES + 1 }, (_, i) => ({ file: `f${i}.ts`, lines: ["x"] }));
    const s = buildSummary({ repo: "app", rows: [{ project: "a", target: "lint", outcome: Outcome.Fail }], failures, rerun: [] });
    expect(s.text).toContain("... and 1 more files");
  });
});

describe("buildSummary", () => {
  const rows = parseNxRun(MIXED).rows;

  test("all pass exits 0, with no rerun block", () => {
    const s = buildSummary({ repo: "app", rows: parseNxRun(PASS_ALL).rows, failures: [], rerun: [], totalMs: 4200 });
    expect(s.exitCode).toBe(0);
    expect(s.text).toContain("2/2 passed, 1 from cache in 4.2s");
    expect(s.text).not.toContain("rerun");
  });

  test("mixed lists failures first, groups by file and gives the rerun command", () => {
    const s = buildSummary({ repo: "app", rows, failures: failuresByFile(parseNxRun(MIXED)), rerun: nxRerun(rows) });
    expect(s.exitCode).toBe(1);
    expect(s.text.split("\n")[1]).toContain("b:test");
    expect(s.text).toContain("1/3 passed");
    expect(s.text).toContain("src/foo.ts");
    expect(s.text).toContain("overbridge check app -- nx run-many -t test -p b --output-style=static");
    expect(s.text).toContain("overbridge check app -- nx run-many -t typecheck -p b --output-style=static");
  });

  test("a table with no cache data shows a dash and no cache total", () => {
    const s = buildSummary({ repo: "app", rows: [{ project: "x", target: "lint", outcome: Outcome.Pass, durationMs: 1500, queueWaitMs: 200 }], failures: [], rerun: [] });
    expect(s.text).toContain("x:lint");
    expect(s.text).toContain("1.5s");
    expect(s.text).not.toContain("from cache");
  });

  test("killed and timed out rows fail the run", () => {
    expect(outcomeOfExit(124)).toBe(Outcome.Timeout);
    expect(outcomeOfExit(137)).toBe(Outcome.Killed);
    const s = buildSummary({ repo: "app", rows: [{ project: "(run)", target: "test", outcome: Outcome.Timeout }], failures: [], rerun: ["nx run-many -t test -p a"] });
    expect(s.exitCode).toBe(124);
    expect(s.text).toContain("timeout");
  });
});

describe("checkChanged", () => {
  const run = (results: Record<string, StepResult>, plan: Partial<Parameters<typeof checkChanged>[0]> = {}) => {
    const calls: string[][] = [];
    const logs: string[] = [];
    const base = { repo: "app", base: "origin/main", targets: ["lint", "test"], nx: true, commands: {}, split: false };

    return {
      calls,
      logs,
      go: () =>
        checkChanged(
          { ...base, ...plan },
          {
            step: async (cmd) => {
              calls.push(cmd);

              return results[cmd[1] === "show" ? "show" : cmd[0] === "nx" ? "run" : cmd.join(" ")] ?? { code: 0, output: "", wallMs: 1 };
            },
            log: (l) => logs.push(l),
          },
        ),
    };
  };

  test("nx: one run-many over the changed projects, summary logged, failure exits 1 and every target ran", async () => {
    const r = run({ show: { code: 0, output: 'warn\n["a","b"]\n', wallMs: 1 }, run: { code: 1, output: MIXED, wallMs: 5000, queuedMs: 300 } });
    expect(await r.go()).toBe(1);
    expect(r.calls[1]).toEqual(["nx", "run-many", "-t", "lint", "test", "-p", "a,b", "--output-style=static"]);
    expect(r.logs.at(-1)).toContain("src/foo.ts");
    expect(r.logs.at(-1)).toContain("300ms");
  });

  test("nx: all pass exits 0; nothing changed runs nothing", async () => {
    expect(await run({ show: { code: 0, output: '["a"]', wallMs: 1 }, run: { code: 0, output: PASS_ALL, wallMs: 10 } }).go()).toBe(0);
    const none = run({ show: { code: 0, output: "[]", wallMs: 1 } });
    expect(await none.go()).toBe(0);
    expect(none.calls).toHaveLength(1);
  });

  test("nx: a timeout or kill is reported as such, never as a pass", async () => {
    const r = run({ show: { code: 0, output: '["a"]', wallMs: 1 }, run: { code: 124, output: "> nx run a:lint\nok\n", wallMs: 9 } });
    expect(await r.go()).toBe(124);
    expect(r.logs.at(-1)).toContain("timeout");
    expect(r.logs.at(-1)).toContain("rerun only what failed");
  });

  test("nx: exit 1 with no failed task named, and a kill, are never a pass", async () => {
    for (const [code, word] of [[1, "fail"], [137, "killed"], [124, "timeout"]] as const) {
      const r = run({ show: { code: 0, output: '["a"]', wallMs: 1 }, run: { code, output: "boom\n", wallMs: 9 } });
      expect(await r.go()).toBe(code === 1 ? 1 : code);
      expect(r.logs.at(-1)).toContain("(run)");
      expect(r.logs.at(-1)).toContain(word);
      expect(r.logs.at(-1)).toContain("nx run-many -t lint test -p a");
    }
  });

  test("nx: a failed project listing stops with its exit code", async () => {
    expect(await run({ show: { code: 3, output: "nope", wallMs: 1 } }).go()).toBe(3);
  });

  test("no nx: each command is its own step, all run after a failure", async () => {
    const r = run({ "npm run lint": { code: 1, output: "src/a.ts:1:1 bad", wallMs: 2 } }, { nx: false, commands: { lint: "npm run lint", test: "npm test" } });
    expect(await r.go()).toBe(1);
    expect(r.calls).toEqual([["npm", "run", "lint"], ["npm", "test"]]);
    expect(r.logs.at(-1)).toContain("overbridge check app -- npm run lint");
    expect(r.logs.at(-1)).toContain("src/a.ts");
  });

  test("no nx: a chained command fails its row, a missing one is skipped, the rest still run", async () => {
    const r = run({}, { nx: false, commands: { lint: "a && b", test: "npm test" } });
    expect(await r.go()).toBe(1);
    expect(r.calls).toEqual([["npm", "test"]]);
    const missing = run({}, { nx: false, commands: { test: "npm test" } });
    expect(await missing.go()).toBe(0);
    expect(missing.calls).toEqual([["npm", "test"]]);
    const killed = run({ "npm test": { code: 137, output: "", wallMs: 1 } }, { nx: false, commands: { test: "npm test" } });
    expect(await killed.go()).toBe(137);
  });

  test("no nx and no commands configured is an error", async () => {
    expect(await run({}, { nx: false }).go()).toBe(1);
  });
});

test("parseProjectList skips warnings and rejects junk", () => {
  expect(parseProjectList('NX warn\n["a","b"]')).toEqual(["a", "b"]);
  expect(parseProjectList("nothing")).toBeUndefined();
  expect(parseProjectList("[1]")).toBeUndefined();
});
