import { describe, expect, test } from "bun:test";
import { prBadgeFromCache } from "../src/my-badges";
import { parseRef } from "../src/pr-panel-actions";
import type { PrRow } from "../src/pr-rows";
import { MERGED_PAGE_SIZE, mergedQuery, graphqlCommand, rowsFromDetails, searchFromGraphql } from "../src/prs-refresh";
import { badgeText } from "../src/tab-badge";
import type { Json } from "../src/util";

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
    const [r] = rowsFromDetails(JSON.stringify({ data: { nodes: [node()] } }));
    expect(r).toMatchObject({ mergeState: "BEHIND", humanThreads: 1, reviewRequested: true, queued: true, autoMerge: true });
  });

  test("a plain PR leaves the optional flags off", () => {
    const [r] = rowsFromDetails(JSON.stringify({ data: { nodes: [node({ isInMergeQueue: false, autoMergeRequest: null, reviewRequests: { nodes: [] }, reviewThreads: { nodes: [] } })] } }));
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

    const { merged } = searchFromGraphql(JSON.stringify({ data: { search: { nodes: [] }, recent: { nodes: recent } } }));
    expect(merged).toEqual([expect.objectContaining({ number: 3, merged: true, updatedAt: "2026-12-01T01:00:00Z", draft: false })]);
  });

  test("the command asks for the merged search too, a day back, sized small", () => {
    const now = Date.parse("2026-12-01T10:00:00Z");
    expect(mergedQuery(["o"], now)).toBe("is:pr is:merged author:@me merged:>=2026-11-30 user:o sort:updated-desc");
    const cmd = graphqlCommand([], 100, now).join(" ");
    expect(cmd).toContain("m=is:pr is:merged author:@me merged:>=2026-11-30");
    expect(cmd).toContain(`first:${MERGED_PAGE_SIZE}`);
  });
});

describe("badge", () => {
  const cache = (rows: PrRow[]): Json => JSON.parse(JSON.stringify({ rows }));

  test("@prs counts each stage, worst first, and leaves out merged rows", () => {
    const b = prBadgeFromCache(cache([row({ merged: true }), row(), row({ ci: "failure" }), row({ mergeable: "CONFLICTING" }), row()]), () => false, "prs");
    expect(b?.count).toBe(4);
    expect(b?.summary).toBe("󰉁1 󰅙1 󰗠2");
    expect(badgeText(b!, 30)).toBe("󰉁1 󰅙1 󰗠2");
    expect(badgeText(b!, 7)).toBe("󰉁1 󰅙1 …");
  });

  test("the reviews badge keeps one icon per PR", () => {
    expect(prBadgeFromCache(cache([row(), row()]))?.summary).toBeUndefined();
  });

  test("a silenced PR is left out of the @prs count", () => {
    const quiet = row({ url: "https://github.com/o/r/pull/2", number: 2 });
    const b = prBadgeFromCache(cache([row(), quiet]), (r) => r.url === quiet.url, "prs");
    expect(b?.count).toBe(1);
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
});

