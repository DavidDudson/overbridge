import { describe, expect, test } from "bun:test";
import { AssertionRule, countAssertions, exitCodeFor, findAssertionProblems, GateMode, mask, renderFindings, Severity, testBlocks } from "../src/assertion-gate";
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

  test("mask keeps length and newlines", () => {
    const src = 'a("x\\"y"); /* c\nd */ // e\nb';

    expect(mask(src)).toHaveLength(src.length);
    expect(mask(src).split("\n")).toHaveLength(src.split("\n").length);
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

  test("fewer assertions in a file warns", () => {
    expect(run("test/a.test.ts", "", [], ["  expect(1).toBe(1);", "  expect(2).toBe(2);"]).some((x) => x.message.includes("2 fewer"))).toBe(true);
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
    git: (args: string[]) => (args[0] === "merge-base" ? base : d),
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

  test("a failed git read fails the run", () => {
    expect(runAssertions({ base: "origin/main", mode: GateMode.Fail, helpers: [] }, deps([], undefined))).toBe(1);
    expect(runAssertions({ base: "origin/main", mode: GateMode.Fail, helpers: [] }, deps([], diff, ""))).toBe(1);
  });
});
