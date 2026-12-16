import { describe, expect, test } from "bun:test";
import { prBadgeFromCache } from "../src/my-badges";
import { actionSucceeded, parseRef, runPanelAction } from "../src/pr-panel-actions";
import { actionForKey, keyStep, watchKeyStep } from "../src/prlist-run";
import { WatchMark } from "../src/watch";
import type { PrRow } from "../src/pr-rows";
import { MERGED_PAGE_SIZE, mergedQuery, graphqlCommand, rowsFromDetails, searchFromGraphql } from "../src/prs-refresh";
import { legendFor, linesOf, prsView, watchSummary } from "../src/prs-view";
import { badgeText } from "../src/tab-badge";
import type { Json } from "../src/util";
import { textWidth } from "../src/term";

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
    const widths = new Set(prsView.render(ordered, { ...ui, selected: 1 }).map((l) => textWidth(strip(l))));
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

  test("the root config's bindings follow the pane's own keys in the legend", () => {
    expect(legendFor(undefined, undefined, "C copy link")).toEndWith("q quit   C copy link");
    expect(legendFor(undefined)).toEndWith("q quit");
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

  test("success is told from failure by the message", () => {
    for (const ok of ["merged PR #7", "PR #7 ready for review", "PR #7: branch updated", "PR #7: auto-merge on", "PR #7: auto-merge off", "PR #7: rerunning 2 failed runs"]) expect(actionSucceeded(ok)).toBe(true);

    for (const bad of ["PR #7: not mergeable", "PR #7: no failed workflow run to rerun", "stack merge failed: x"]) expect(actionSucceeded(bad)).toBe(false);
  });
});

describe("keyStep", () => {
  const ready = row({ number: 9, url: "https://github.com/o/r/pull/9", head: "abc" });
  const find = (rows: PrRow[]) => (url: string) => rows.find((r) => r.url === url);

  test("a merge asks first, then y or enter runs it", () => {
    const ask = keyStep(undefined, "m", ready, false, find([ready]));
    expect(ask).toMatchObject({ handled: true, pending: { action: "merge" }, message: "merge o/r#9? y/enter to confirm, any other key cancels" });
    expect(ask.run).toBeUndefined();
    expect(keyStep(ask.pending, "y", ready, false, find([ready])).run).toEqual({ action: "merge", row: ready });
    expect(keyStep(ask.pending, "enter", ready, false, find([ready])).run?.action).toBe("merge");
  });

  test("any other key cancels", () => {
    const ask = keyStep(undefined, "m", ready, false, find([ready]));
    expect(keyStep(ask.pending, "x", ready, false, find([ready]))).toEqual({ pending: undefined, message: "cancelled", handled: true });
  });

  test("y on a draft marks it ready, but y while confirming a merge confirms it", () => {
    const draft = row({ draft: true });
    expect(keyStep(undefined, "y", draft, false, find([draft])).run?.action).toBe("ready");
    const ask = keyStep(undefined, "m", ready, false, find([ready]));
    expect(keyStep(ask.pending, "y", draft, false, find([ready])).run?.action).toBe("merge");
  });

  test("the merge runs on the row as it is now, and not at all once it left its stage", () => {
    const ask = keyStep(undefined, "m", ready, false, find([ready]));
    const pushed = { ...ready, head: "def" };
    expect(keyStep(ask.pending, "y", ready, false, find([pushed])).run?.row.head).toBe("def");
    const failing = { ...ready, ci: "failure" as const };
    const stale = [keyStep(ask.pending, "y", ready, false, find([failing])), keyStep(ask.pending, "y", ready, false, find([]))];

    for (const s of stale) {
      expect(s.run).toBeUndefined();
      expect(s.message).toBe("the PR changed; not done");
    }
  });

  test("other actions run without asking; a busy pane runs nothing; an unknown key is left alone", () => {
    const behind = row({ mergeState: "BEHIND" });
    expect(keyStep(undefined, "u", behind, false, find([behind])).run?.action).toBe("update");
    expect(keyStep(undefined, "u", behind, true, find([behind]))).toMatchObject({ message: "busy, try again", handled: true });
    expect(keyStep(undefined, "m", ready, true, find([ready])).pending).toBeUndefined();
    expect(keyStep(undefined, "j", ready, false, find([ready])).handled).toBe(false);
  });
});

describe("runPanelAction", () => {
  const calls: string[] = [];
  const exec = (cmd: string[]) => (calls.push(cmd.join(" ")), { ok: true, code: 0, stdout: cmd[1] === "repo" ? '{"squashMergeAllowed":true}' : cmd[2] === "list" ? '[{"databaseId":5,"conclusion":"timed_out"}]' : "", stderr: "" });

  test("each action runs its gh command on the named repo, pinned to the head it was given", () => {
    calls.length = 0;
    expect(runPanelAction("merge", "o/panel-a#7", "abc", exec, "/d")).toBe("merged PR #7");
    expect(calls.at(-1)).toBe("gh pr merge 7 --squash --match-head-commit abc -R o/panel-a");
    expect(runPanelAction("auto", "o/panel-a#7", "abc", exec, "/d")).toBe("PR #7: auto-merge on");
    expect(calls.at(-1)).toBe("gh pr merge 7 --squash --match-head-commit abc --auto -R o/panel-a");
    expect(runPanelAction("no-auto", "o/panel-a#7", undefined, exec, "/d")).toBe("PR #7: auto-merge off");
    expect(runPanelAction("ready", "o/panel-a#7", undefined, exec, "/d")).toBe("PR #7 ready for review");
    expect(calls.at(-1)).toBe("gh pr ready 7 -R o/panel-a");
    expect(runPanelAction("update", "o/panel-a#7", undefined, exec, "/d")).toBe("PR #7: branch updated");
    expect(calls.at(-1)).toBe("gh pr update-branch 7 -R o/panel-a");
    expect(runPanelAction("rerun", "o/panel-a#7", "abc", exec, "/d")).toBe("PR #7: rerunning 1 failed run");
    expect(calls.at(-1)).toBe("gh run rerun 5 --failed -R o/panel-a");
  });

  test("a merge or rerun with no head commit is refused, and a bad reference too", () => {
    calls.length = 0;
    expect(runPanelAction("merge", "o/r#7", undefined, exec, "/d")).toContain("no head commit known");
    expect(runPanelAction("rerun", "o/r#7", undefined, exec, "/d")).toContain("no head commit known");
    expect(runPanelAction("merge", "nope", "abc", exec, "/d")).toBe("not a PR reference: nope");
    expect(calls).toEqual([]);
  });
});

describe("watching", () => {
  const now = Date.parse("2026-12-01T00:10:00Z");
  const ui = { selected: 0, offset: 0, height: 12, width: 120, message: "", now };
  const watched = row();
  const marks = new Map([[watched.url, WatchMark.Watching]]);

  test("a watched row shows an eye, a paused one a sleep sign, and the border when the watch last ran", () => {
    const out = prsView.render([watched], { ...ui, watch: { marks, checkedAt: now - 3 * 60_000 } }).map(strip).join("\n");
    expect(out).toContain("󰛐");
    expect(out).toContain("󰛐 1 checked 3m ago");
    expect(prsView.render([watched], { ...ui, watch: { marks: new Map([[watched.url, WatchMark.Paused]]) } }).map(strip).join("\n")).toContain("󰒲");
    expect(prsView.render([watched], ui).map(strip).join("\n")).not.toContain("󰛐");
  });

  test("every line keeps the frame width with the eye column", () => {
    const widths = new Set(prsView.render([watched, row({ number: 2, url: "u2" })], { ...ui, watch: { marks } }).map((l) => textWidth(strip(l))));
    expect(widths.size).toBe(1);
  });

  test("the legend offers wake and pause on a watched row, resume on a paused one, neither on others", () => {
    expect(legendFor(watched, WatchMark.Watching)).toContain("W wake   w pause watch");
    expect(legendFor(watched, WatchMark.Paused)).toContain("w resume watch");
    expect(legendFor(watched)).not.toContain("W wake");
  });

  test("the border names nothing when nothing is watched and the watch never ran", () => {
    expect(watchSummary(undefined, now)).toEqual([]);
    expect(watchSummary({ marks: new Map(), checkedAt: now - 30_000 }, now)).toEqual(["󰛐 0 checked just now"]);
  });

  test("w toggles any open row; W wakes only a watched one", () => {
    expect(watchKeyStep("w", watched, undefined)).toEqual({ args: ["watch", "toggle", "o/r#1"], progress: "toggling watch on" });
    expect(watchKeyStep("W", watched, WatchMark.Watching)).toEqual({ args: ["watch", "wake", "o/r#1"], progress: "waking the workspace of" });
    expect(watchKeyStep("W", watched, undefined)).toEqual({ message: "o/r#1 is not watched, so it has no workspace to wake" });
    expect(watchKeyStep("W", row({ merged: true }), WatchMark.Watching)).toBeUndefined();
    expect(watchKeyStep("x", watched, WatchMark.Watching)).toBeUndefined();
  });
});
