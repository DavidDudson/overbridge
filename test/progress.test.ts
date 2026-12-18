import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { findingsToFix } from "../src/review-stats";
import { CheckResult, clearLocalFacts, progressFactsPath, readLocalFacts, recordCheckOutcome, recordReviewFindings, recordReviewMarked, updateLocalFacts, withCheck } from "../src/progress-facts";
import { Decision } from "../src/pr-look";
import { prProgressFacts } from "../src/top";

const T0 = 1_700_000_000_000;

describe("prProgressFacts", () => {
  test("a failing head is remembered, and carried over once CI passes on a later head", () => {
    expect(prProgressFacts({ headRefOid: "a", mergeStateStatus: "BEHIND", reviewDecision: Decision.None, humanUnresolved: 0 }, "failing", undefined)).toEqual({
      decision: Decision.None,
      humanThreads: 0,
      behind: true,
      head: "a",
      ciFailedHead: "a",
      checksPending: false,
      hasChecks: false,
    });
    expect(prProgressFacts({ headRefOid: "b" }, "mergeable", { ciFailedHead: "a" })).toEqual({ head: "b", ciFailedHead: "a", checksPending: false, hasChecks: false });
    expect(prProgressFacts({}, "pending", undefined)).toEqual({ checksPending: false, hasChecks: false });
  });
  test("human threads carry over when the thread read fails, and running checks are noted", () => {
    expect(prProgressFacts({ statusCheckRollup: [{ status: "IN_PROGRESS" }] }, "pending", { humanThreads: 3 })).toEqual({ humanThreads: 3, checksPending: true, hasChecks: true });
    expect(prProgressFacts({ humanUnresolved: 0 }, "pending", { humanThreads: 3 }).humanThreads).toBe(0);
  });
});

describe("progress facts store", () => {
  let meta: string;

  beforeEach(() => {
    meta = mkdtempSync(join(tmpdir(), "overbridge-progress-"));
  });

  afterEach(() => rmSync(meta, { recursive: true, force: true }));

  test("checks, findings and the mark round-trip", () => {
    recordCheckOutcome("w", "lint", CheckResult.Failed, T0, meta);
    recordCheckOutcome("w", "lint", CheckResult.Passed, T0 + 1, meta);
    recordReviewFindings("w", 2, T0 + 2, meta);
    recordReviewMarked("w", T0 + 3, meta);
    expect(readLocalFacts("w", meta)).toEqual({ checks: { lint: { failAt: T0, okAt: T0 + 1 } }, review: { at: T0 + 2, findings: 2 }, markedAt: T0 + 3 });
  });
  test("the file is private, and a file from before checks were keyed by command loses its checks", () => {
    recordReviewFindings("w", 1, T0, meta);
    expect(statSync(progressFactsPath("w", meta)).mode & 0o777).toBe(0o600);
    writeFileSync(progressFactsPath("w", meta), JSON.stringify({ checks: { test: { failAt: T0 } }, review: { at: T0, findings: 1 } }));
    expect(readLocalFacts("w", meta)).toEqual({ review: { at: T0, findings: 1 } });
  });
  test("a missing or junk file reads as nothing", () => {
    expect(readLocalFacts("none", meta)).toEqual({});
    updateLocalFacts("w", () => JSON.parse('{"checks":{"a":"x","b":{"okAt":"y"}},"review":{"at":1}}'), meta);
    expect(readLocalFacts("w", meta)).toEqual({ checks: { b: {} } });
  });
  test("a lock left by a crashed writer is broken once stale", () => {
    const lock = `${progressFactsPath("w", meta)}.lock`;
    mkdirSync(lock, { recursive: true });
    const old = new Date(Date.now() - 60_000);
    utimesSync(lock, old, old);
    recordCheckOutcome("w", "lint", CheckResult.Passed, T0, meta);
    expect(readLocalFacts("w", meta).checks).toEqual({ lint: { okAt: T0 } });
  });
  test("clearing forgets every fact", () => {
    recordReviewFindings("w", 1, T0, meta);
    clearLocalFacts("w", meta);
    expect(readLocalFacts("w", meta)).toEqual({});
  });
  test("findings to fix count change-requested and nits, not future ones", () => {
    const tally = (changeRequested: number, nit: number, future: number) => ({ name: "x", inScope: true, found: { changeRequested, nit, future }, kept: { changeRequested, nit, future } });
    expect(findingsToFix({ reviewers: [tally(1, 2, 3), tally(0, 1, 0)] })).toBe(4);
  });
  test("withCheck keeps the group's other outcome", () => {
    expect(withCheck({ checks: { a: { okAt: 1 } } }, "a", CheckResult.Failed, 2)).toEqual({ checks: { a: { okAt: 1, failAt: 2 } } });
  });
});
