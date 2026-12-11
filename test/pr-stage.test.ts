import { describe, expect, test } from "bun:test";
import { actionsOf, needsMe, nextOf, PrAction, sectionsOf, Stage, stageOf, type StageInput } from "../src/pr-stage";

const pr = (over: Partial<StageInput> = {}): StageInput => ({ draft: false, ci: "success", decision: "APPROVED", mergeable: "MERGEABLE", mergeState: "CLEAN", ...over });

describe("stageOf", () => {
  test("a clean approved PR is ready to merge", () => {
    expect(stageOf(pr())).toBe(Stage.Ready);
    expect(nextOf(pr())).toBe("merge");
    expect(actionsOf(pr())).toEqual([PrAction.Merge, PrAction.Auto]);
  });

  test("a PR waiting only on a gate is in review, never offered a merge", () => {
    const gated = pr({ gated: true });

    expect(stageOf(gated)).toBe(Stage.Review);
    expect(actionsOf(gated)).not.toContain(PrAction.Merge);
  });

  test("an older cache row with no merge state still reads", () => {
    expect(stageOf({ draft: false })).toBe(Stage.Ready);
  });

  test("merged and queued override every other state", () => {
    expect(stageOf(pr({ merged: true, ci: "failure" }))).toBe(Stage.Merged);
    expect(stageOf(pr({ queued: true, mergeable: "CONFLICTING" }))).toBe(Stage.Queued);
    expect(nextOf(pr({ queued: true }))).toBe("in merge queue");
  });

  test("auto-merge does not hide what blocks it", () => {
    expect(stageOf(pr({ autoMerge: true, ci: "failure" }))).toBe(Stage.Failing);
    expect(stageOf(pr({ autoMerge: true, mergeable: "CONFLICTING" }))).toBe(Stage.Conflict);
    expect(nextOf(pr({ autoMerge: true, ci: "pending" }))).toBe("wait: CI+auto");
    expect(actionsOf(pr({ autoMerge: true, ci: "pending" }))).toEqual([PrAction.NoAuto]);
    expect(actionsOf(pr({ queued: true }))).toEqual([]);
  });

  test("worst first: conflict, failing, changes, behind, draft, running, review, ready", () => {
    expect(stageOf(pr({ mergeable: "CONFLICTING", ci: "failure" }))).toBe(Stage.Conflict);
    expect(stageOf(pr({ mergeState: "DIRTY" }))).toBe(Stage.Conflict);
    expect(stageOf(pr({ ci: "failure", decision: "CHANGES_REQUESTED" }))).toBe(Stage.Failing);
    expect(stageOf(pr({ decision: "CHANGES_REQUESTED", mergeState: "BEHIND" }))).toBe(Stage.Changes);
    expect(stageOf(pr({ mergeState: "BEHIND", draft: true }))).toBe(Stage.Behind);
    expect(stageOf(pr({ draft: true, ci: "pending" }))).toBe(Stage.Draft);
    expect(stageOf(pr({ ci: "pending", decision: "REVIEW_REQUIRED" }))).toBe(Stage.Running);
    expect(stageOf(pr({ decision: "REVIEW_REQUIRED", mergeState: "BLOCKED" }))).toBe(Stage.Review);
  });

  test("unresolved human threads count as changes requested", () => {
    expect(stageOf(pr({ humanThreads: 2 }))).toBe(Stage.Changes);
    expect(nextOf(pr({ humanThreads: 1 }))).toBe("reply to 1 thread");
    expect(nextOf(pr({ humanThreads: 3 }))).toBe("reply to 3 threads");
    expect(nextOf(pr({ decision: "CHANGES_REQUESTED" }))).toBe("address review");
  });

  test("blocked by branch rules with no review asked of anyone is not offered a merge", () => {
    const blocked = pr({ decision: "", mergeState: "BLOCKED" });
    expect(stageOf(blocked)).toBe(Stage.Review);
    expect(nextOf(blocked)).toBe("blocked by rules");
    expect(actionsOf(blocked)).not.toContain(PrAction.Merge);
  });
});

describe("next step and actions", () => {
  test("review: ask for one, or wait for the one asked", () => {
    expect(nextOf(pr({ decision: "REVIEW_REQUIRED", mergeState: "BLOCKED" }))).toBe("request review");
    expect(nextOf(pr({ decision: "REVIEW_REQUIRED", mergeState: "BLOCKED", reviewRequested: true }))).toBe("wait: reviewer");
  });

  test("a draft can be marked ready at any stage; only a green one is told to", () => {
    expect(nextOf(pr({ draft: true }))).toBe("mark ready");
    expect(nextOf(pr({ draft: true, ci: "pending" }))).toBe("wait: CI");
    expect(actionsOf(pr({ draft: true }))).toEqual([PrAction.Ready]);
    expect(actionsOf(pr({ draft: true, ci: "failure" }))).toEqual([PrAction.Rerun, PrAction.Ready]);
  });

  test("each stage offers only what applies", () => {
    expect(actionsOf(pr({ mergeState: "BEHIND" }))).toEqual([PrAction.Update]);
    expect(actionsOf(pr({ ci: "failure" }))).toEqual([PrAction.Rerun]);
    expect(actionsOf(pr({ mergeable: "CONFLICTING" }))).toEqual([]);
    expect(actionsOf(pr({ ci: "pending" }))).toEqual([PrAction.Auto]);
    expect(actionsOf(pr({ merged: true }))).toEqual([]);
  });
});

describe("sectionsOf", () => {
  test("groups in stage order, keeps row order inside, drops empty stages", () => {
    const rows = [
      { ...pr(), n: 1 },
      { ...pr({ mergeable: "CONFLICTING" }), n: 2 },
      { ...pr(), n: 3 },
      { ...pr({ ci: "failure" }), n: 4 },
    ];

    const out = sectionsOf(rows);
    expect(out.map((s) => s.stage)).toEqual([Stage.Conflict, Stage.Failing, Stage.Ready]);
    expect(out[2]!.rows.map((r) => r.n)).toEqual([1, 3]);
  });
});

describe("needsMe", () => {
  test.each<[string, Partial<StageInput>, boolean]>([
    ["conflict", { mergeable: "CONFLICTING" }, true],
    ["failing", { ci: "failure" }, true],
    ["changes", { decision: "CHANGES_REQUESTED" }, true],
    ["behind", { mergeState: "BEHIND" }, true],
    ["ready", {}, true],
    ["running", { ci: "pending" }, false],
    ["queued", { queued: true }, false],
    ["merged", { merged: true }, false],
    ["draft with CI pending", { draft: true, ci: "pending" }, false],
    ["draft with CI green", { draft: true }, true],
    ["review asked of someone", { decision: "REVIEW_REQUIRED", mergeState: "BLOCKED", reviewRequested: true }, false],
    ["review asked of no one", { decision: "REVIEW_REQUIRED", mergeState: "BLOCKED" }, true],
  ])("%s", (_name, over, mine) => {
    expect(needsMe(pr(over))).toBe(mine);
  });
});
