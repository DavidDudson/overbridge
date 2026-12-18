import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { barCells, barText, Cell, leastAdvanced, groupReached, StageGroup, type LocalFacts, type PrFacts, progressOf, type ProgressFacts, rawCells, Stage, STAGES, workspaceProgress } from "../src/progress";
import { findingsToFix } from "../src/review-stats";
import { CheckResult, clearLocalFacts, progressFactsPath, readLocalFacts, recordCheckOutcome, recordReviewFindings, recordReviewMarked, updateLocalFacts, withCheck } from "../src/progress-facts";
import { Decision } from "../src/pr-look";
import type { ReviewerStatus } from "../src/reviewers";
import { prProgressFacts, type TopLink } from "../src/top";

const T0 = 1_700_000_000_000;

/** Facts for a workspace with nothing recorded; each test adds what it is about. */
const facts = (over: Partial<ProgressFacts> = {}): ProgressFacts => ({ local: {}, merged: false, busy: false, ...over });

/** An open, non-draft PR whose CI is green and no reviewer has run. */
const pr = (over: Partial<PrFacts> = {}): PrFacts => ({ status: "pending", draft: false, reviewers: [], ...over });

const reviewer = (state: ReviewerStatus["state"], name: ReviewerStatus["name"] = "Copilot"): ReviewerStatus => ({ name, state });

/** Local facts after one passing check and a clean mob-review: the usual state when a PR opens. */
const shipped = (): LocalFacts => ({ checks: { test: { okAt: T0 } }, review: { at: T0, findings: 0 } });

describe("progressOf", () => {
  test("nothing recorded: plan is current and every cell pending", () => {
    const p = progressOf(facts());
    expect(p.current).toBe(Stage.Plan);
    expect(STAGES.every((s) => p.cells[s] === Cell.Pending)).toBe(true);
    expect(p.text).toBe("plan");
  });
  test("implement shows its stack layer", () => {
    const p = progressOf(facts({ phase: { phase: "implement", layer: { n: 2, of: 3 }, at: T0 } }));
    expect(p.cells.plan).toBe(Cell.Done);
    expect(p.current).toBe(Stage.Implement);
    expect(p.text).toBe("implement · 2/3");
  });
  test("a check run during implement leaves implement current", () => {
    const p = progressOf(facts({ phase: { phase: "implement", at: T0 }, local: { checks: { lint: { failAt: T0 } } } }));
    expect(p.current).toBe(Stage.Implement);
    expect(p.cells["check-fix"]).toBe(Cell.Failed);
  });
  test("a failed check after implement: the gate ran, its fix cell is red and current", () => {
    const p = progressOf(facts({ phase: { phase: "mob-review", at: T0 }, local: { checks: { lint: { failAt: T0 + 1 }, test: { okAt: T0 } } } }));
    expect(p.cells.check).toBe(Cell.Done);
    expect(p.cells["check-fix"]).toBe(Cell.Failed);
    expect(p.current).toBe(Stage.CheckFix);
    expect(p.text).toBe("check fixes · lint");
  });
  test("a group that passed and then failed again is failing", () => {
    expect(progressOf(facts({ local: { checks: { lint: { okAt: T0, failAt: T0 + 1 } } } })).cells["check-fix"]).toBe(Cell.Failed);
  });
  test("a failure fixed by a later pass is done; never failing is clean", () => {
    expect(progressOf(facts({ local: { checks: { lint: { failAt: T0, okAt: T0 + 1 } } } })).cells["check-fix"]).toBe(Cell.Done);
    expect(progressOf(facts({ local: { checks: { lint: { okAt: T0 } } } })).cells["check-fix"]).toBe(Cell.Clean);
  });
  test("a busy agent on a failed current cell is fixing it", () => {
    const p = progressOf(facts({ busy: true, local: { checks: { lint: { failAt: T0 } } } }));
    expect(p.cells["check-fix"]).toBe(Cell.Running);
  });
  test("mob review: running in its phase, then findings to fix until marked", () => {
    expect(progressOf(facts({ phase: { phase: "mob-review", at: T0 } })).cells["mob-review"]).toBe(Cell.Running);
    const found = facts({ local: { review: { at: T0, findings: 3 } } });
    expect(progressOf(found).cells["review-fix"]).toBe(Cell.Failed);
    expect(progressOf(found).text).toBe("review fixes · 3 findings");
    expect(progressOf(facts({ local: { review: { at: T0, findings: 3 }, markedAt: T0 + 1 } })).cells["review-fix"]).toBe(Cell.Done);
    expect(progressOf(facts({ local: { review: { at: T0, findings: 0 } } })).cells["review-fix"]).toBe(Cell.Clean);
    expect(progressOf(facts({ local: { review: { at: T0 + 2, findings: 1 }, markedAt: T0 + 1 } })).cells["review-fix"]).toBe(Cell.Failed);
  });
  test("a review from before the current mob-review phase does not count", () => {
    const p = progressOf(facts({ phase: { phase: "mob-review", at: T0 + 5 }, local: { review: { at: T0, findings: 0 } } }));
    expect(p.cells["mob-review"]).toBe(Cell.Running);
  });
});

describe("progressOf, pull request stages", () => {
  test("a draft PR is the current cell", () => {
    const p = progressOf(facts({ local: shipped(), pr: pr({ draft: true, status: "blocked" }) }));
    expect(p.current).toBe(Stage.Pr);
    expect(p.text).toBe("PR · draft");
  });
  test("CI running, then failing", () => {
    expect(progressOf(facts({ local: shipped(), pr: pr() })).text).toBe("CI · running");
    const failing = progressOf(facts({ local: shipped(), pr: pr({ status: "failing" }) }));
    expect(failing.cells.ci).toBe(Cell.Done);
    expect(failing.current).toBe(Stage.CiFix);
    expect(failing.text).toBe("CI fixes · failing");
  });
  test("AI review running, then feedback to fix", () => {
    expect(progressOf(facts({ local: shipped(), pr: pr({ status: "blocked", reviewers: [reviewer("reviewing")] }) })).text).toBe("AI review · Copilot");
    const fb = progressOf(facts({ local: shipped(), pr: pr({ status: "blocked", reviewers: [reviewer("comments", "CodeRabbit"), reviewer("reviewed")] }) }));
    expect(fb.current).toBe(Stage.AiFix);
    expect(fb.text).toBe("AI fixes · CodeRabbit");
  });
  test("no AI reviewer: both AI cells do not apply", () => {
    const p = progressOf(facts({ local: shipped(), pr: pr({ status: "mergeable", reviewers: [reviewer("none")] }) }));
    expect(p.cells["ai-review"]).toBe(Cell.NotApplicable);
    expect(p.cells["ai-fix"]).toBe(Cell.NotApplicable);
  });
  test("a conflict fails sync main, and leaves CI unknown", () => {
    const p = progressOf(facts({ local: shipped(), pr: pr({ status: "conflict" }) }));
    expect(p.cells.ci).toBe(Cell.Skipped);
    expect(p.current).toBe(Stage.SyncMain);
    expect(p.text).toBe("sync main · conflicts");
  });
  test("mergeable: every cell up to it done, the bar cyan", () => {
    const p = progressOf(facts({ local: shipped(), pr: pr({ status: "mergeable", reviewers: [reviewer("reviewed")], layer: { n: 1, of: 2 } }) }));
    expect(p.mergeable).toBe(true);
    expect(p.text).toBe("mergeable (stack 1/2)");
    expect(STAGES.slice(0, STAGES.indexOf(Stage.Mergeable) + 1).every((s) => p.cells[s] !== Cell.Pending && p.cells[s] !== Cell.Failed && p.cells[s] !== Cell.Running)).toBe(true);
    expect(barCells(p).filter((c) => c.glyph !== "│" && c.color !== "grey").every((c) => c.color === "cyan")).toBe(true);
  });
  test("a PR opened without local checks skips them instead of sitting on them", () => {
    const p = progressOf(facts({ pr: pr() }));
    expect(p.cells.check).toBe(Cell.Skipped);
    expect(p.current).toBe(Stage.Ci);
  });
  test("merged: every cell settled and purple, even with local findings left open", () => {
    const p = progressOf(facts({ merged: true, local: { checks: { lint: { failAt: T0 } }, review: { at: T0, findings: 2 } } }));
    expect(p.current).toBe(Stage.Merged);
    expect(p.text).toBe("merged");
    expect(STAGES.every((s) => p.cells[s] === Cell.Done || p.cells[s] === Cell.Clean)).toBe(true);
    expect(barCells(p).filter((c) => c.glyph !== "│").every((c) => c.color === "purple")).toBe(true);
  });
  test("a closed PR says so", () => {
    expect(progressOf(facts({ pr: pr({ status: "closed" }) })).text).toBe("closed PR");
  });
});

describe("PR review facts", () => {
  test("CI failed on an earlier head: running while the fix builds, done once green", () => {
    expect(progressOf(facts({ local: shipped(), pr: pr({ head: "b", ciFailedHead: "a" }) })).cells["ci-fix"]).toBe(Cell.Running);
    expect(progressOf(facts({ local: shipped(), pr: pr({ status: "blocked", head: "b", ciFailedHead: "a" }) })).cells["ci-fix"]).toBe(Cell.Done);
    expect(progressOf(facts({ local: shipped(), pr: pr({ status: "blocked" }) })).cells["ci-fix"]).toBe(Cell.Clean);
    expect(rawCells(facts({ local: shipped(), pr: pr({ head: "a", ciFailedHead: "a" }) }))["ci-fix"]).toBe(Cell.Pending);
  });
  test("green checks on a PR still waiting for review finish CI, so human review is current", () => {
    const p = progressOf(facts({ local: shipped(), pr: pr({ status: "pending", checksPending: false, decision: Decision.ReviewRequired }) }));
    expect(p.cells.ci).toBe(Cell.Done);
    expect(p.current).toBe(Stage.HumanReview);
    expect(progressOf(facts({ local: shipped(), pr: pr({ status: "pending", checksPending: true }) })).current).toBe(Stage.Ci);
  });
  test("green CI that finished after a local check failure clears it; earlier green CI does not", () => {
    const local: LocalFacts = { ...shipped(), checks: { lint: { failAt: T0 }, test: { okAt: T0 } } };
    expect(progressOf(facts({ local })).cells["check-fix"]).toBe(Cell.Failed);
    expect(progressOf(facts({ local, pr: pr({ status: "blocked", ciAt: T0 + 1 }) })).cells["check-fix"]).toBe(Cell.Done);
    expect(progressOf(facts({ local, pr: pr({ status: "blocked", ciAt: T0 - 1 }) })).cells["check-fix"]).toBe(Cell.Failed);
    expect(progressOf(facts({ local, pr: pr({ status: "blocked" }) })).cells["check-fix"]).toBe(Cell.Failed);
    expect(progressOf(facts({ local, pr: pr({ status: "failing", ciAt: T0 + 1 }) })).cells["check-fix"]).toBe(Cell.Failed);
  });
  test("no checks after a CI failure are checks still to register: CI waits and the fix runs", () => {
    const cells = rawCells(facts({ local: shipped(), pr: pr({ status: "blocked", checksPending: false, hasChecks: false, head: "b", ciFailedHead: "a" }) }));
    expect([cells.ci, cells["ci-fix"]]).toEqual([Cell.Pending, Cell.Running]);
  });
  test("a required review with open threads from people puts the fixes first", () => {
    const p = progressOf(facts({ local: shipped(), pr: pr({ status: "blocked", decision: Decision.ReviewRequired, humanThreads: 1 }) }));
    expect(p.current).toBe(Stage.HumanFix);
  });
  test("a mergeable PR is less advanced than a merged one", () => {
    const merged = progressOf(facts({ merged: true }));
    const ready = progressOf(facts({ local: shipped(), pr: pr({ status: "mergeable", decision: Decision.Approved }) }));
    expect(ready.mergeable).toBe(true);
    expect(leastAdvanced([merged, ready])).toBe(ready);
  });
  test("a mergeable PR with review findings left open is not shown mergeable, and the failed cell stays red", () => {
    const p = progressOf(facts({ local: { ...shipped(), review: { at: T0, findings: 2 } }, pr: pr({ status: "mergeable", decision: Decision.Approved }) }));
    expect(p.mergeable).toBe(false);
    expect(p.current).toBe(Stage.ReviewFix);
    expect(barCells(p).filter((c) => c.color === "red")).toHaveLength(1);
  });
  test("a PR with no checks has no CI cells and leaves a local failure failing", () => {
    const local: LocalFacts = { ...shipped(), checks: { "eslint .": { failAt: T0 } } };
    const p = progressOf(facts({ local, pr: pr({ status: "blocked", checksPending: false, hasChecks: false }) }));
    expect([p.cells.ci, p.cells["ci-fix"]]).toEqual([Cell.NotApplicable, Cell.NotApplicable]);
    expect(p.cells["check-fix"]).toBe(Cell.Failed);
  });
  test("failing commands are named by their tool, once each", () => {
    const local: LocalFacts = { checks: { "just test a": { failAt: T0 }, "just test b": { failAt: T0 }, "just test c": { okAt: T0 } } };
    expect(progressOf(facts({ local })).text).toBe("check fixes · test");
  });
  test("with no review decision read, open human threads are still fixes", () => {
    expect(progressOf(facts({ local: shipped(), pr: pr({ status: "blocked", humanThreads: 1 }) })).cells["human-fix"]).toBe(Cell.Failed);
  });
  test("review required: human review is current and waiting", () => {
    const p = progressOf(facts({ local: shipped(), pr: pr({ status: "blocked", decision: Decision.ReviewRequired }) }));
    expect(p.current).toBe(Stage.HumanReview);
    expect(p.text).toBe("human review · waiting");
  });
  test("changes requested and open threads are human fixes", () => {
    const p = progressOf(facts({ local: shipped(), pr: pr({ status: "blocked", decision: Decision.ChangesRequested, humanThreads: 2 }) }));
    expect(p.cells["human-review"]).toBe(Cell.Done);
    expect(p.current).toBe(Stage.HumanFix);
    expect(p.text).toBe("human fixes · changes requested, 2 unresolved");
  });
  test("no review required: both human cells do not apply", () => {
    const p = progressOf(facts({ local: shipped(), pr: pr({ status: "mergeable", decision: Decision.None }) }));
    expect(p.cells["human-review"]).toBe(Cell.NotApplicable);
    expect(p.cells["human-fix"]).toBe(Cell.NotApplicable);
  });
  test("approved is done and clean", () => {
    const p = progressOf(facts({ local: shipped(), pr: pr({ status: "mergeable", decision: Decision.Approved }) }));
    expect([p.cells["human-review"], p.cells["human-fix"]]).toEqual([Cell.Done, Cell.Clean]);
  });
  test("behind its base fails sync main", () => {
    const p = progressOf(facts({ local: shipped(), pr: pr({ status: "blocked", decision: Decision.Approved, behind: true }) }));
    expect(p.current).toBe(Stage.SyncMain);
    expect(p.text).toBe("sync main · behind main");
  });
});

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

describe("bar", () => {
  test("16 cells in four groups split by a bar", () => {
    const text = barText(barCells(progressOf(facts())));
    expect(text).toBe("□□□□□□│□□□│□□□□│□□□");
  });
  test("each cell state has its glyph and colour", () => {
    const p = progressOf(facts({ local: { checks: { lint: { okAt: T0 } }, review: { at: T0, findings: 2 } } }));
    const cells = barCells(p).filter((c) => c.glyph !== "│");
    expect(cells.slice(0, 6).map((c) => `${c.glyph}${c.color}`)).toEqual(["■green", "■green", "■green", "▪green", "■green", "■red"]);
  });
});

describe("workspaceProgress", () => {
  const link = (status: TopLink["status"], over: Partial<NonNullable<TopLink["pr"]>> = {}): TopLink => ({
    label: "PR #1",
    url: "u",
    status,
    pr: { repo: "app", number: 1, title: "t", draft: false, dir: "/x", stack: [], ...over },
  });

  test("the least advanced claimed PR decides", () => {
    const p = workspaceProgress({ links: [link("mergeable"), link("failing", { number: 2 })] }, undefined, shipped(), false);
    expect(p.current).toBe(Stage.CiFix);
  });
  test("an unclaimed stack layer does not decide", () => {
    expect(workspaceProgress({ links: [link("failing", { claimed: false })] }, undefined, {}, false).current).toBe(Stage.Plan);
  });
  test("a closed PR sorts after an open one, and a merged link reads as merged", () => {
    expect(workspaceProgress({ links: [link("closed"), link("failing", { number: 2 })] }, undefined, shipped(), false).current).toBe(Stage.CiFix);
    expect(workspaceProgress({ links: [link("merged")] }, undefined, {}, false).current).toBe(Stage.Merged);
  });
  test("a stack layer's group comes from its own PR", () => {
    const layer = (status: TopLink["status"]) => ({ status, pr: { draft: false, reviewers: [] } });
    expect(groupReached(layer("pending"))).toBe(StageGroup.Remote);
    expect(groupReached(layer("mergeable"))).toBe(StageGroup.Land);
    expect(groupReached(layer("merged"))).toBe(StageGroup.Land);
  });
  test("merged wins over the links", () => {
    expect(workspaceProgress({ links: [link("pending")], merged: { app: "abc" } }, undefined, {}, false).current).toBe(Stage.Merged);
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
