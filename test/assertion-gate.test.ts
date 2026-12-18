import { describe, expect, test } from "bun:test";
import { addedFile, AssertionRule, countAssertions, exitCodeFor, findAssertionProblems, GateMode, mask, renderFindings, Severity, testBlocks } from "../src/assertion-gate";
import { runAssertions } from "../src/assertion-run";
import { parseDiff } from "../src/focused-diff";

const diffOf = (path: string, added: string[], removed: string[] = [], start = 1) =>
  [
    `diff --git a/${path} b/${path}`,
    `--- a/${path}`,
    `+++ b/${path}`,
    `@@ -${start},${removed.length} +${start},${added.length} @@`,
    ...removed.map((l) => `-${l}`),
    ...added.map((l) => `+${l}`),
    "",
  ].join("\n");

const run = (path: string, src: string, added: string[], removed: string[] = []) => findAssertionProblems(parseDiff(diffOf(path, added, removed)), { read: () => src });

describe("A: tests with no assertion", () => {
  test("a changed test with no expect fails", () => {
    const src = 'test("does a thing", () => {\n  doIt();\n});\n';
    const f = run("test/a.test.ts", src, src.trimEnd().split("\n"));

    expect(f).toHaveLength(1);
    expect(f[0]).toMatchObject({ rule: AssertionRule.NoAssertions, severity: Severity.Fail, line: 1 });
    expect(f[0]!.message).toContain("does a thing");
  });

  test("expect, assert and helper calls count", () => {
    const src = 'test("a", () => {\n  expect(1).toBe(1);\n});\nit("b", () => {\n  assert.equal(1, 1);\n});\ntest("c", () => {\n  checkOk(x);\n});\n';
    const lines = src.trimEnd().split("\n");

    expect(findAssertionProblems(parseDiff(diffOf("test/a.test.ts", lines)), { read: () => src })).toHaveLength(1);
    expect(findAssertionProblems(parseDiff(diffOf("test/a.test.ts", lines)), { read: () => src, helpers: ["checkOk"] })).toHaveLength(0);
  });

  test("an assertion inside a nested callback counts", () => {
    const src = 'test("a", async () => {\n  await Promise.all([1].map(async (n) => {\n    expect(n).toBe(1);\n  }));\n});\n';

    expect(run("src/x.spec.ts", src, src.trimEnd().split("\n"))).toHaveLength(0);
  });

  test("expect in a string or comment does not count", () => {
    const src = 'test("a", () => {\n  // expect(1).toBe(1)\n  log("expect(2)");\n});\n';

    expect(run("test/a.test.ts", src, src.trimEnd().split("\n"))).toHaveLength(1);
  });

  test("expect.assertions(0) and hasAssertions are not assertions", () => {
    expect(countAssertions("test('a', () => { expect.assertions(0); expect.hasAssertions(); })")).toBe(0);
  });

  test("an untouched test is not judged", () => {
    const src = 'test("old", () => {\n  doIt();\n});\ntest("new", () => {\n  expect(1).toBe(1);\n});\n';

    expect(findAssertionProblems(parseDiff(diffOf("test/a.test.ts", ["  expect(1).toBe(1);"], [], 5)), { read: () => src })).toHaveLength(0);
  });

  test("test.each reads as one call", () => {
    const src = 'test.each([1, 2])("n %d", (n) => {\n  expect(n).toBeGreaterThan(0);\n});\n';

    expect(testBlocks(src)).toHaveLength(1);
    expect(run("test/a.test.ts", src, src.trimEnd().split("\n"))).toHaveLength(0);
  });

  test("a non-test file is not read", () => {
    expect(run("src/a.ts", 'test("x", () => {});', ['test("x", () => {});'])).toHaveLength(0);
  });

  test("a quote inside a regex literal does not swallow the next lines", () => {
    const src = 'test("a", () => {\n  const s = x.replace(/"/g, "");\n  expect(s).toBe(1);\n});\n';

    expect(run("test/a.test.ts", src, src.trimEnd().split("\n"))).toHaveLength(0);
  });

  test("expectedCount() is not an assertion", () => {
    expect(countAssertions("test('a', () => { expectedCount(); })")).toBe(0);
    expect(countAssertions("test('a', () => { assertEquals(1, 1); })")).toBe(1);
  });

  test("mask blanks strings and comments, keeping length and newlines", () => {
    const src = 'a("x\\"y"); /* c\nd */ // e\nb';

    expect(mask(src)).toBe('a("    ");     \n         \nb');
  });

  test("an unreadable changed test file warns instead of passing silently", () => {
    const f = findAssertionProblems(parseDiff(diffOf("test/a.test.ts", ["x"])), { read: () => undefined });

    expect(f).toHaveLength(1);
    expect(f[0]).toMatchObject({ severity: Severity.Warn });
  });

  test("a new untracked file is judged as all added lines", () => {
    const src = 'test("n", () => {\n  go();\n});\n';

    expect(findAssertionProblems([addedFile("test/new.test.ts", src)], { read: () => src })).toHaveLength(1);
  });
});

describe("B: coverage thresholds", () => {
  test("a lowered threshold fails", () => {
    const f = findAssertionProblems(parseDiff(diffOf("vitest.config.ts", ["      lines: 70,"], ["      lines: 80,"])), { read: () => undefined });

    expect(f).toHaveLength(1);
    expect(f[0]).toMatchObject({ rule: AssertionRule.ThresholdLowered, severity: Severity.Fail });
  });

  test("a removed threshold fails, a raised one passes", () => {
    expect(findAssertionProblems(parseDiff(diffOf("jest.config.js", [], ["  branches: 90,"])), { read: () => undefined })).toHaveLength(1);
    expect(findAssertionProblems(parseDiff(diffOf("jest.config.js", ["  branches: 95,"], ["  branches: 90,"])), { read: () => undefined })).toHaveLength(0);
  });

  test("a value that moved is kept, two values with one raised is lowered", () => {
    expect(findAssertionProblems(parseDiff(diffOf("vitest.config.ts", ["  lines: 90,"], ["  lines: 80,"], 3)), { read: () => undefined })).toHaveLength(0);
    expect(findAssertionProblems(parseDiff(diffOf("vitest.config.ts", ["  lines: 90,", "  lines: 50,"], ["  lines: 80,", "  lines: 70,"])), { read: () => undefined })).toHaveLength(1);
  });

  test("an equal value does not fire, a deleted coverage file does", () => {
    expect(findAssertionProblems(parseDiff(diffOf("jest.config.js", ["  lines: 80,"], ["  lines: 80,"])), { read: () => undefined })).toHaveLength(0);

    const deleted = diffOf(".nycrc.json", [], ['  "lines": 80,']).replace("--- a/.nycrc.json", "deleted file mode 100644\n--- a/.nycrc.json");

    expect(findAssertionProblems(parseDiff(deleted), { read: () => undefined })).toHaveLength(1);
  });

  test("bunfig coverageThreshold", () => {
    expect(findAssertionProblems(parseDiff(diffOf("bunfig.toml", ["coverageThreshold = 0.5"], ["coverageThreshold = 0.8"])), { read: () => undefined })).toHaveLength(1);
  });
});

describe("C: weakened assertions", () => {
  test("strong matcher swapped for a weak one warns", () => {
    const f = run("test/a.test.ts", "", ["  expect(x).toBeTruthy();"], ["  expect(x).toEqual({ a: 1 });"]);

    expect(f.some((x) => x.rule === AssertionRule.Weakened && x.message.includes("weak"))).toBe(true);
    expect(f.every((x) => x.severity === Severity.Warn)).toBe(true);
  });

  test("an added skip warns", () => {
    expect(run("test/a.test.ts", "", ['test.skip("x", () => {});'], ['test("x", () => {});']).some((x) => x.message.includes("skipped"))).toBe(true);
  });

  test("a skip that was already there is not new; todo and xit are", () => {
    expect(run("test/a.test.ts", "", ['test.skip("x", () => {});'], ['test.skip("x", () => {});']).some((x) => x.message.includes("skipped"))).toBe(false);
    expect(run("test/a.test.ts", "", ['it.todo("x");']).some((x) => x.message.includes("skipped"))).toBe(true);
    expect(run("test/a.test.ts", "", ['xit("x", () => {});']).some((x) => x.message.includes("skipped"))).toBe(true);
  });

  test("fewer assertions in a file warns", () => {
    expect(run("test/a.test.ts", "", [], ["  expect(1).toBe(1);", "  expect(2).toBe(2);"]).some((x) => x.message.includes("2 fewer"))).toBe(true);
  });
});

describe("test budget", () => {
  const lines = (n: number, text = "  x();") => Array.from({ length: n }, () => text);
  const files = (...parts: [string, string[]][]) => parseDiff(parts.map(([p, a]) => diffOf(p, a)).join("\n"));
  const gate = (f: ReturnType<typeof files>) => findAssertionProblems(f, { read: () => "" });

  test.each([
    ["a snapshot call fails", "test/a.test.ts", ["  expect(out).toMatchSnapshot();"], Severity.Fail],
    ["an insta snapshot fails", "crates/x/tests/a.rs", ["    insta::assert_snapshot!(out);"], Severity.Fail],
    ["an inline snapshot only warns", "test/a.test.ts", ["  expect(out).toMatchInlineSnapshot(`x`);"], Severity.Warn],
  ])("%s", (_name, path, added, severity) => {
    const f = gate(files([path, added])).filter((x) => x.rule === AssertionRule.Snapshot);

    expect(f.map((x) => x.severity)).toEqual([severity]);
  });

  test("a new .snap file fails", () => {
    const f = findAssertionProblems([addedFile("test/__snapshots__/a.test.ts.snap", "exports[`x`] = `1`;\n")], { read: () => "" }).filter((x) => x.rule === AssertionRule.Snapshot);

    expect(f.map((x) => x.severity)).toEqual([Severity.Fail]);
  });

  test("a snapshot named in a comment or string is not one", () => {
    const added = ["  // was toMatchSnapshot() before", '  const note = "x.toMatchSnapshot(";'];

    expect(gate(files(["test/a.test.ts", added])).filter((x) => x.rule === AssertionRule.Snapshot)).toEqual([]);
  });

  test("a snapshot call in source code is not a test finding", () => {
    expect(gate(files(["src/a.ts", ["  return toMatchSnapshot(x);"]])).filter((x) => x.rule === AssertionRule.Snapshot)).toEqual([]);
  });

  test.each([
    ["70 test lines over 30 source lines warns", 70, 30, 1],
    ["70 test lines over 35 source lines is exactly 2x and passes", 70, 35, 0],
    ["60 test lines over no source passes the floor", 60, 0, 0],
    ["61 test lines over no source warns", 61, 0, 1],
  ])("%s", (_name, tests, source, warns) => {
    const parts: [string, string[]][] = [["test/a.test.ts", lines(tests)]];

    if (source) parts.push(["src/a.ts", lines(source)]);

    expect(gate(files(...parts)).filter((x) => x.rule === AssertionRule.TestHeavy)).toHaveLength(warns);
  });

  test("rust test files count as tests and fixtures count as neither", () => {
    expect(gate(files(["crates/x/src/a_tests.rs", lines(61)], ["test/fixtures/big.json", lines(500)])).some((x) => x.rule === AssertionRule.TestHeavy)).toBe(true);
    expect(gate(files(["test/fixtures/big.json", lines(500)])).some((x) => x.rule === AssertionRule.TestHeavy)).toBe(false);
  });

  test.each([
    ["8 mocks and 2 assertions warn", 8, 2, 1],
    ["7 mocks do not", 7, 0, 0],
    ["8 mocks against 8 assertions do not", 8, 8, 0],
  ])("%s", (_name, mocks, asserts, warns) => {
    const added = [...lines(mocks, "  vi.fn();"), ...lines(asserts, "  expect(1).toBe(1);")];

    expect(gate(files(["test/a.test.ts", added])).filter((x) => x.rule === AssertionRule.MockHeavy)).toHaveLength(warns);
  });
});

describe("test budget, rust", () => {
  test("rust assert macros count against mock lines", () => {
    const mocks = Array.from({ length: 8 }, () => "    let m = MockThing::new(); #[automock]");
    const asserts = Array.from({ length: 8 }, () => "    assert_eq!(a, b);");
    const run = (added: string[]) => findAssertionProblems(parseDiff(diffOf("crates/x/tests/a.rs", added)), { read: () => "" }).filter((x) => x.rule === AssertionRule.MockHeavy);

    expect(run(mocks)).toHaveLength(1);
    expect(run([...mocks, ...asserts])).toEqual([]);
  });
});

describe("exit code and output", () => {
  const fail = { rule: AssertionRule.NoAssertions, severity: Severity.Fail, file: "t.test.ts", line: 3, message: "m" } as const;
  const warn = { ...fail, severity: Severity.Warn } as const;


  test("only a fail finding under mode fail exits 1", () => {
    expect(exitCodeFor([fail], GateMode.Fail)).toBe(1);
    expect(exitCodeFor([warn], GateMode.Fail)).toBe(0);
    expect(exitCodeFor([fail], GateMode.Warn)).toBe(0);
  });

  test("render names file and line", () => {
    expect(renderFindings([fail], GateMode.Fail)).toContain("FAIL  t.test.ts:3  m");
    expect(renderFindings([], GateMode.Fail)).toContain("no assertion problems");
  });
});

describe("runAssertions", () => {
  const diff = diffOf("test/a.test.ts", ['test("x", () => {', "  go();", "});"]);

  const deps = (log: string[], d: string | undefined = diff, base: string | undefined = "abc") => ({
    git: (args: string[]) => (args[0] === "merge-base" ? base : args[0] === "ls-files" ? "" : d),
    readFile: () => 'test("x", () => {\n  go();\n});\n',
    log: (l: string) => log.push(l),
  });

  test("fails on a finding, passes in warn and off", () => {
    const log: string[] = [];

    expect(runAssertions({ base: "origin/main", mode: GateMode.Fail, helpers: [] }, deps(log))).toBe(1);
    expect(log.join("\n")).toContain("has no assertion");
    expect(runAssertions({ base: "origin/main", mode: GateMode.Warn, helpers: [] }, deps([]))).toBe(0);
    expect(runAssertions({ base: "origin/main", mode: GateMode.Off, helpers: [] }, deps([]))).toBe(0);
  });

  test("a failed git read fails the run only in fail mode", () => {
    expect(runAssertions({ base: "origin/main", mode: GateMode.Fail, helpers: [] }, deps([], undefined))).toBe(1);
    expect(runAssertions({ base: "origin/main", mode: GateMode.Fail, helpers: [] }, deps([], diff, ""))).toBe(1);
    expect(runAssertions({ base: "origin/main", mode: GateMode.Warn, helpers: [] }, deps([], undefined))).toBe(0);
    expect(runAssertions({ base: "origin/main", mode: GateMode.Warn, helpers: [] }, deps([], diff, ""))).toBe(0);
  });

  test("off never runs git", () => {
    const log: string[] = [];
    let called = false;

    expect(runAssertions({ base: "origin/main", mode: GateMode.Off, helpers: [] }, { git: () => ((called = true), undefined), readFile: () => undefined, log: (l) => log.push(l) })).toBe(0);
    expect(called).toBe(false);
    expect(log).toEqual([]);
  });

  test("an untracked test file is scanned", () => {
    const log: string[] = [];
    const d = { git: (a: string[]) => (a[0] === "merge-base" ? "abc" : a[0] === "ls-files" ? "test/new.test.ts\nsrc/x.ts\n" : ""), readFile: () => 'test("n", () => {\n  go();\n});\n', log: (l: string) => log.push(l) };

    expect(runAssertions({ base: "origin/main", mode: GateMode.Fail, helpers: [] }, d)).toBe(1);
    expect(log.join("\n")).toContain("test/new.test.ts:1");
  });
});
