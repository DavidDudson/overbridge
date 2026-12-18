import { describe, expect, test } from "bun:test";
import type { ReviewerTally, ReviewRecord } from "../src/history";
import type { SortState } from "../src/table-sort";
import { REVIEW_DEFAULTS, filterChoices, nextFilter, renderMobReview, reviewerList, runList, runLine } from "../src/perf-review";
import type { WsReview } from "../src/review-metrics";

const t = (name: string, o: Partial<ReviewerTally> = {}): ReviewerTally => ({ name, inScope: true, found: { changeRequested: 0, nit: 1, future: 0 }, kept: { changeRequested: 0, nit: 1, future: 0 }, status: "ok", ...o });
const rec = (at: number, repo: string, ws: string, reviewers: ReviewerTally[], o: Partial<ReviewRecord> = {}): WsReview => ({ ws, record: { kind: "review", at, repo, tree: `t${at}`, own: true, reviewers, skipped: [], status: "ok", ...o } });
const RUNS: SortState = { column: "runs", desc: true };
const all = [rec(100, "app", "w1", [t("a", { ms: 60_000 }), t("b", { ms: 600_000 })], { trigger: "ship-pr", branch: "feat/x" }), rec(200, "lib", "w2", [t("a", { ms: 60_000 })])];

describe("the Mob review view", () => {
  test("lists reviewers ordered by the chosen sort, filtered by repo and workspace", () => {
    expect(reviewerList(all, {}, { column: "use/min", desc: true }).map((r) => r.name)).toEqual(["a", "b"]);
    expect(reviewerList(all, {}, RUNS).map((r) => r.name)).toEqual(["a", "b"]);
    expect(reviewerList(all, { repo: "app" }, RUNS)[0]?.runs).toBe(1);
    expect(reviewerList(all, { ws: "w2" }, RUNS).map((r) => r.name)).toEqual(["a"]);
  });

  test("lists panels newest first", () => {
    expect(runList(all, {}).map((r) => r.record.at)).toEqual([200, 100]);
  });

  test("filters cycle through the choices and back to none", () => {
    const { repos, workspaces } = filterChoices(all);
    expect(repos).toEqual(["app", "lib"]);
    expect(workspaces).toEqual(["w1", "w2"]);
    expect([nextFilter(repos, undefined), nextFilter(repos, "app"), nextFilter(repos, "lib")]).toEqual(["app", "lib", undefined]);
  });

  test("renders a framed reviewers table and a runs table", () => {
    const state = { mode: "reviewers", sort: REVIEW_DEFAULTS.reviewers } as const;
    const screen = renderMobReview({ list: { kind: "reviewers", rows: reviewerList(all, {}) }, selected: 0, offset: 0, height: 24, width: 140, windowLabel: "7d", state, message: "", now: 1000 });
    expect(screen.length).toBe(24);
    expect(screen.join("\n")).toContain("use/min");
    const runs = renderMobReview({ list: { kind: "review runs", rows: runList(all, {}) }, selected: 1, offset: 0, height: 24, width: 140, windowLabel: "7d", state: { ...state, mode: "runs" }, message: "", now: 1000 });
    expect(runs.join("\n")).toContain("ship-pr");
    expect(runLine(all[0]!, 100 + 3_600_000)).toContain("1h");
  });

  test("an empty view says how it fills", () => {
    expect(renderMobReview({ list: { kind: "reviewers", rows: [] }, selected: 0, offset: 0, height: 24, width: 100, windowLabel: "7d", state: { mode: "reviewers", sort: RUNS } }).join("\n")).toContain("no mob-review panels yet");
  });
});
