import { describe, expect, test } from "bun:test";
import { age, readPrs, renderPrList, rowsFromSearch, searchCommand } from "../src/prlist-run";

const hit = { number: 7, title: "Fix", url: "https://github.com/o/r/pull/7", repository: { nameWithOwner: "o/r" }, author: { login: "a" }, isDraft: false, updatedAt: "2026-11-11T00:00:00Z" };

describe("pr lists", () => {
  test("search command scopes to orgs and the list kind", () => {
    const mine = searchCommand("prs", ["DavidDudson", "megaport"]);
    expect(mine).toContain("--author=@me");
    expect(mine).toContain("--owner=DavidDudson");
    expect(mine).toContain("--owner=megaport");
    expect(searchCommand("reviews", [])).toContain("--review-requested=@me");
    expect(searchCommand("reviews", []).some((a) => a.startsWith("--owner"))).toBe(false);
  });
  test("rows from gh output", () => {
    expect(rowsFromSearch(JSON.stringify([hit]))[0]).toMatchObject({ repo: "o/r", number: 7, author: "a", draft: false });
  });
  test("failed gh throws its first line", async () => {
    await expect(readPrs("prs", [], () => ({ ok: false, code: 1, stdout: "", stderr: "boom\nmore" }))).rejects.toThrow("boom");
  });
  test("age", () => {
    const now = Date.parse("2026-11-11T03:00:00Z");
    expect(age("2026-11-11T00:00:00Z", now)).toBe("3h");
    expect(age("nope", now)).toBe("");
  });
  test("render marks selection and empty state", () => {
    expect(renderPrList("reviews", [], { selected: 0, offset: 0, height: 10, width: 80 }).join("\n")).toContain("nothing waiting for your review");
    expect(renderPrList("prs", rowsFromSearch(JSON.stringify([hit])), { selected: 0, offset: 0, height: 10, width: 80 }).join("\n")).toContain("o/r");
  });
});

import { type Node, mergeRows, filterOrgs, requestedOf, rowFromNode, rowsFromReviews, searchString } from "../src/review-batch";
import { cellsFor, columnsFor, linesOf, reviewsView, split } from "../src/reviews-view";
import { textWidth } from "../src/term";

const node = (over: Partial<Node> = {}): Node => ({
  number: 9, title: "Add thing", url: "https://github.com/DavidDudson/r/pull/9", isDraft: false, updatedAt: "2026-11-11T00:00:00Z",
  mergeable: "CONFLICTING", reviewDecision: "REVIEW_REQUIRED", author: { login: "bob" }, repository: { nameWithOwner: "DavidDudson/r" },
  reviewRequests: { nodes: [{ requestedReviewer: { __typename: "Team", slug: "core", organization: { login: "DavidDudson" } } }, { requestedReviewer: { __typename: "Bot", login: "copilot-pull-request-reviewer" } }] },
  latestReviews: { nodes: [] }, comments: { nodes: [] }, reviewThreads: { nodes: [] },
  commits: { nodes: [{ commit: { statusCheckRollup: { state: "FAILURE", contexts: { nodes: [] } } } }] },
  ...over,
});

describe("reviews data", () => {
  test("search string scopes to me and the org", () => {
    expect(searchString("me", "DavidDudson")).toContain("review-requested:me org:DavidDudson");
    expect(searchString("me")).not.toContain("org:");
  });
  test("a team request is a team row; naming me makes it direct", () => {
    const team = rowFromNode(node(), "me");
    expect(team).toMatchObject({ group: "team", via: "DavidDudson/core", mergeable: "CONFLICTING", ci: "failure", decision: "REVIEW_REQUIRED" });
    expect(team.bots?.find((b) => b.name === "Copilot")?.state).toBe("reviewing");
    const direct = { reviewRequests: { nodes: [{ requestedReviewer: { __typename: "User", login: "Me" } }] } };
    expect(rowFromNode(node(direct), "me").group).toBe("direct");
    expect(requestedOf(node(direct), "me")).toEqual({ direct: true, teams: [] });
  });
  test("a row carries its head and base branches, and whether its head is a fork's", () => {
    expect(rowFromNode(node({ headRefName: "feat/b", baseRefName: "feat/a", isCrossRepository: true }), "me")).toMatchObject({ branch: "feat/b", base: "feat/a", crossRepo: true });
    expect(rowFromNode(node(), "me").crossRepo).toBeUndefined();
  });
  test("a pending rollup lists its running checks, and a cut check list is marked", () => {
    const rollup = (hasNextPage: boolean) => ({ commits: { nodes: [{ commit: { statusCheckRollup: { state: "PENDING", contexts: { pageInfo: { hasNextPage }, nodes: [{ __typename: "StatusContext", context: "UI Review", state: "PENDING" }] } } } }] } });
    const whole = rowFromNode(node(rollup(false)), "me");
    const cut = rowFromNode(node(rollup(true)), "me");

    expect(whole).toMatchObject({ ci: "pending", pending: ["UI Review"] });
    expect(whole.checksCut).toBeUndefined();
    expect(cut.checksCut).toBe(true);
    expect(rowFromNode(node(), "me").pending).toBeUndefined();
  });
  test("rows from a response, deduped and filtered to the org", () => {
    const json = JSON.stringify({ data: { search: { nodes: [node(), {}, node({ number: 10, url: "https://github.com/other/x/pull/10", repository: { nameWithOwner: "other/x" } })] } } });
    const rows = rowsFromReviews(json, "me");

    expect(rows).toHaveLength(2);
    expect(mergeRows([rows, rows])).toHaveLength(2);
    expect(filterOrgs(rows, ["DavidDudson"]).map((r) => r.number)).toEqual([9]);
    expect(filterOrgs(rows, [])).toHaveLength(2);
  });
  test("readPrs reviews: one search per org, login first", async () => {
    const calls: string[][] = [];

    const rows = await readPrs("reviews", ["DavidDudson"], (cmd) => {
      calls.push(cmd);

      return { ok: true, code: 0, stdout: cmd[2] === "user" ? "me\n" : JSON.stringify({ data: { search: { nodes: [node()] } } }), stderr: "" };
    });

    expect(rows).toHaveLength(1);
    expect(calls).toHaveLength(2);
    expect(calls[1]!.join(" ")).toContain("org:DavidDudson");
  });
});

describe("reviews view", () => {
  const mk = (n: number, group: "direct" | "team") => ({ ...rowFromNode(node({ number: n }), "me"), group });

  test("split into sections, a header before each group that has rows", () => {
    const rows = [mk(2, "team"), mk(1, "direct"), mk(3, "team")];
    expect(split(rows)).toMatchObject({ direct: [{ number: 1 }], team: [{ number: 2 }, { number: 3 }] });
    expect(linesOf(rows)).toEqual([{ header: "direct", count: 1 }, { row: 0 }, { header: "team", count: 2 }, { row: 1 }, { row: 2 }]);
    expect(linesOf([mk(2, "team")])).toEqual([{ header: "team", count: 1 }, { row: 0 }]);
  });
  test("scrolling keeps the selected row and the header that leads its section on screen", () => {
    const rows = [mk(1, "direct"), ...Array.from({ length: 10 }, (_, i) => mk(10 + i, "team"))];
    expect(reviewsView.scroll!(rows, 1, 0, 4)).toBe(0);
    expect(reviewsView.scroll!(rows, 4, 0, 4)).toBe(3);
    expect(reviewsView.scroll!(rows, 10, 0, 4)).toBe(9);
    expect(reviewsView.scroll!(rows, 0, 9, 4)).toBe(0);
  });
  test("narrow panes drop optional columns, never the repo or the bots", () => {
    const keys = columnsFor(70).map((c) => c.key);
    expect(keys).toContain("copilot");
    expect(keys).toContain("rabbit");
    expect(keys).not.toContain("author");
    expect(columnsFor(200).map((c) => c.key)).toContain("author");
  });
  test("conflict shows and pulses", () => {
    const r = mk(1, "direct");
    expect(cellsFor(r, 0, true).merge).toMatchObject({ color: "red" });
    expect(cellsFor(r, 0, true).merge.text).toContain("󰉁");
    expect(cellsFor(r, 600, true).merge.text).toContain("󰈸");
    expect(cellsFor(r, 600, false).merge.text).toContain("󰉁");
  });
  test("one frame like Pull Requests: a column header, a section per group, the legend and counts", () => {
    const rows = [mk(1, "direct"), mk(2, "team")];
    const out = renderPrList("reviews", rows, { selected: 0, offset: 0, height: 24, width: 120 });
    expect(out).toHaveLength(24);
    expect(out.every((l) => textWidth(l.replace(/\x1b\[[0-9;]*m/g, "")) === 120)).toBe(true);
    const plain = out.map((l) => l.replace(/\x1b\[[0-9;]*m/g, ""));
    expect(plain[0]).toContain("Pull Request Reviews");
    expect(plain.filter((l) => l.includes("copilot"))).toHaveLength(1);
    expect(plain[2]).toContain("Asked of me (1)");
    expect(plain[4]).toContain("Asked of my teams (1)");
    expect(plain.join("\n")).toContain("core");
    expect(plain.at(-1)).toContain("1 direct · 1 via teams");
  });
  test("an empty list says so", () => {
    const text = renderPrList("reviews", [], { selected: 0, offset: 0, height: 20, width: 100 }).join("\n");
    expect(text).toContain("nothing waiting for your review");
  });
});
