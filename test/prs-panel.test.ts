import { describe, expect, test } from "bun:test";
import { prBadgeFromCache } from "../src/my-badges";
import { actionSucceeded, parseRef } from "../src/pr-panel-actions";
import { actionForKey } from "../src/prlist-run";
import type { PrRow } from "../src/pr-rows";
import { MERGED_PAGE_SIZE, mergedQuery, graphqlCommand, rowsFromGraphql } from "../src/prs-refresh";
import { legendFor, linesOf, prsView } from "../src/prs-view";
import { badgeText } from "../src/tab-badge";
import type { Json } from "../src/util";

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const row = (over: Partial<PrRow> = {}): PrRow => ({ repo: "o/r", number: 1, title: "t", url: "https://github.com/o/r/pull/1", author: "a", draft: false, updatedAt: "2026-12-01T00:00:00Z", ci: "success", decision: "APPROVED", mergeable: "MERGEABLE", mergeState: "CLEAN", ...over });

const node = (over: Record<string, Json> = {}) => ({
  number: 7,
  url: "https://github.com/o/r/pull/7",
  title: "Fix",
  isDraft: false,
  updatedAt: "2026-11-11T00:00:00Z",
  state: "OPEN",
  mergeable: "MERGEABLE",
  mergeStateStatus: "BEHIND",
  reviewDecision: "REVIEW_REQUIRED",
  author: { login: "a" },
  repository: { nameWithOwner: "o/r" },
  reviewRequests: { nodes: [{ requestedReviewer: { __typename: "User", login: "bob" } }] },
  reviewThreads: { nodes: [{ isResolved: false, comments: { nodes: [{ author: { login: "bob", __typename: "User" } }] } }] },
  isInMergeQueue: true,
  autoMergeRequest: { enabledAt: "2026-11-11T00:00:00Z" },
  ...over,
});

describe("rows", () => {
  test("a row carries the merge state, human threads, requested review, queue and auto-merge", () => {
    const [r] = rowsFromGraphql(JSON.stringify({ data: { search: { nodes: [node()] } } }));
    expect(r).toMatchObject({ mergeState: "BEHIND", humanThreads: 1, reviewRequested: true, queued: true, autoMerge: true });
  });

  test("a plain PR leaves the optional flags off", () => {
    const [r] = rowsFromGraphql(JSON.stringify({ data: { search: { nodes: [node({ isInMergeQueue: false, autoMergeRequest: null, reviewRequests: { nodes: [] }, reviewThreads: { nodes: [] } })] } } }));
    expect(r).not.toHaveProperty("queued");
    expect(r).not.toHaveProperty("autoMerge");
    expect(r).not.toHaveProperty("reviewRequested");
    expect(r).not.toHaveProperty("humanThreads");
  });

  test("recent merges come from the same call, as merged rows, and only MERGED ones", () => {
    const recent = [
      { number: 3, url: "https://github.com/o/r/pull/3", title: "Done", state: "MERGED", mergedAt: "2026-12-01T01:00:00Z", updatedAt: "2026-12-01T02:00:00Z", author: { login: "a" }, repository: { nameWithOwner: "o/r" } },
      { number: 4, url: "https://github.com/o/r/pull/4", title: "Closed", state: "CLOSED", repository: { nameWithOwner: "o/r" } },
    ];

    const rows = rowsFromGraphql(JSON.stringify({ data: { search: { nodes: [] }, recent: { nodes: recent } } }));
    expect(rows).toEqual([expect.objectContaining({ number: 3, merged: true, updatedAt: "2026-12-01T01:00:00Z", draft: false })]);
  });

  test("the command asks for the merged search too, a day back, sized small", () => {
    const now = Date.parse("2026-12-01T10:00:00Z");
    expect(mergedQuery(["o"], now)).toBe("is:pr is:merged author:@me merged:>=2026-11-30 user:o sort:updated-desc");
    const cmd = graphqlCommand([], 100, now).join(" ");
    expect(cmd).toContain("m=is:pr is:merged author:@me merged:>=2026-11-30");
    expect(cmd).toContain(`first:${MERGED_PAGE_SIZE}`);
  });
});

describe("sections", () => {
  const rows = [row({ number: 1 }), row({ number: 2, mergeable: "CONFLICTING" }), row({ number: 3 }), row({ number: 4, merged: true })];
  const ordered = prsView.order(rows);
  const ui = { selected: 0, offset: 0, height: 20, width: 100, message: "", now: 0 };

  test("order groups by stage; merged goes last", () => {
    expect(ordered.map((r) => r.number)).toEqual([2, 1, 3, 4]);
  });

  test("a header precedes each stage with its count, and each row names its next step", () => {
    const out = prsView.render(ordered, ui).map(strip).join("\n");
    expect(out).toContain("Conflicting (1)");
    expect(out).toContain("Ready to merge (2)");
    expect(out).toContain("Merged (1)");
    expect(out).toContain("fix conflicts");
    expect(out).toContain("merge");
    expect(out).toContain("3 open · 3 need you · 1 conflicting");
  });

  test("lines interleave headers and row indexes", () => {
    expect(linesOf(ordered).map((l) => ("header" in l ? l.header : l.row))).toEqual(["conflict", 0, "ready", 1, 2, "merged", 3]);
  });

  test("scroll keeps the selected row and, for a section's first row, its header on screen", () => {
    expect(prsView.scroll!(ordered, 0, 0, 3)).toBe(0);
    // row 2 is on line 4 (zero-based); with 3 lines on screen the window starts at line 2
    expect(prsView.scroll!(ordered, 2, 0, 3)).toBe(2);
    // moving back up to row 1, the first of "ready", shows its header at line 2
    expect(prsView.scroll!(ordered, 1, 3, 3)).toBe(2);
    expect(prsView.scroll!(ordered, 0, 3, 3)).toBe(0);
  });

  test("every line is one width, with a selected, a quiet and a coloured row", () => {
    const widths = new Set(prsView.render(ordered, { ...ui, selected: 1 }).map((l) => strip(l).length));
    expect(widths.size).toBe(1);
  });

  test("nothing listed says so", () => {
    expect(prsView.render([], ui).map(strip).join("\n")).toContain("no open PRs of yours");
  });

  test("a message replaces the legend", () => {
    expect(prsView.render(ordered, { ...ui, message: "merged PR #1" }).map(strip).join("\n")).toContain("merged PR #1");
  });
});

describe("keys", () => {
  test("the legend leads with the keys of the selected row, none for a merged one", () => {
    expect(legendFor(row())).toStartWith("m merge   A auto-merge   j/k move");
    expect(legendFor(row({ merged: true }))).toStartWith("j/k move");
    expect(legendFor(undefined)).toStartWith("j/k move");
  });

  test("a key acts only when the row's stage allows it", () => {
    expect(actionForKey("m", row())).toBe("merge");
    expect(actionForKey("m", row({ draft: true }))).toBeUndefined();
    expect(actionForKey("y", row({ draft: true }))).toBe("ready");
    expect(actionForKey("u", row({ mergeState: "BEHIND" }))).toBe("update");
    expect(actionForKey("R", row({ ci: "failure" }))).toBe("rerun");
    expect(actionForKey("A", row({ autoMerge: true }))).toBe("no-auto");
    expect(actionForKey("m", row({ merged: true }))).toBeUndefined();
    expect(actionForKey("m", undefined)).toBeUndefined();
  });
});

describe("badge", () => {
  const cache = (rows: PrRow[]): Json => JSON.parse(JSON.stringify({ rows }));

  test("@prs counts each stage, worst first, and leaves out merged rows", () => {
    const b = prBadgeFromCache(cache([row({ merged: true }), row(), row({ ci: "failure" }), row({ mergeable: "CONFLICTING" }), row()]), () => false, "prs");
    expect(b?.count).toBe(4);
    expect(b?.summary).toBe("💥1 ❌1 🟢2");
    expect(badgeText(b!, 30)).toBe("💥1 ❌1 🟢2");
    expect(badgeText(b!, 9)).toBe("💥1 ❌1 …");
  });

  test("the reviews badge keeps one icon per PR", () => {
    expect(prBadgeFromCache(cache([row(), row()]))?.summary).toBeUndefined();
  });

  test("an empty @prs list has no summary", () => {
    expect(prBadgeFromCache(cache([]), () => false, "prs")).toEqual({ count: 0, icons: [] });
  });
});

describe("panel actions", () => {
  test("a reference is owner/name#n", () => {
    expect(parseRef("o/r#12")).toEqual({ repo: "o/r", number: 12 });
    expect(parseRef("o/r")).toBeUndefined();
    expect(parseRef("12")).toBeUndefined();
  });

  test("success is told from failure by the message", () => {
    for (const ok of ["merged PR #7", "PR #7 ready for review", "PR #7: branch updated", "PR #7: auto-merge on", "PR #7: auto-merge off", "PR #7: rerunning 2 failed runs"]) expect(actionSucceeded(ok)).toBe(true);

    for (const bad of ["PR #7: not mergeable", "PR #7: no failed workflow run to rerun", "stack merge failed: x"]) expect(actionSucceeded(bad)).toBe(false);
  });
});
