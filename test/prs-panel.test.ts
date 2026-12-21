import { describe, expect, test } from "bun:test";
import { prBadgeFromCache } from "../src/my-badges";
import { parseRef } from "../src/pr-panel-actions";
import type { PrRow } from "../src/pr-rows";
import { badgeText } from "../src/tab-badge";
import type { Json } from "../src/util";

const row = (over: Partial<PrRow> = {}): PrRow => ({ repo: "o/r", number: 1, title: "t", url: "https://github.com/o/r/pull/1", author: "a", draft: false, updatedAt: "2026-12-01T00:00:00Z", ci: "success", decision: "APPROVED", mergeable: "MERGEABLE", mergeState: "CLEAN", ...over });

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

