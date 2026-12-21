import { describe, expect, test } from "bun:test";
import { expiryDue, localReviewRows } from "../src/local-review";
import { localReviewBadgeOf } from "../src/my-badges";
import { IceboxReason, ReviewStatus, type State, type WorkspaceState, workspaceFault } from "../src/state";

const NOW = Date.parse("2026-12-11T12:00:00Z");
const MINUTE = 60_000;
const IDLE = 30;

const mark = { summary: "adds the local review lane", at: "2026-12-11T11:00:00Z", heads: { app: "a".repeat(40) } };

const workspace = (over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "2026-12-01T00:00:00Z", repos: { app: { branch: "feat/1-x" } }, localReview: mark, ...over });

const stateOf = (workspaces: Record<string, WorkspaceState>): State => ({ version: 1, workspaces });

const resting = { state: "done" as const, atMs: NOW - IDLE * MINUTE };

describe("expiryDue", () => {
  test("a live mark whose agent rested past the idle time expires", () => {
    expect(expiryDue({ w: workspace(), live: true, agent: resting, focused: false }, NOW, IDLE)).toBe(true);
  });

  test("one minute short of the idle time does not", () => {
    expect(expiryDue({ w: workspace(), live: true, agent: { ...resting, atMs: NOW - (IDLE - 1) * MINUTE }, focused: false }, NOW, IDLE)).toBe(false);
  });

  test.each([
    ["a stale mark", { live: false }],
    ["a focused tab", { focused: true }],
    ["a busy agent", { agent: { state: "busy" as const, atMs: NOW - IDLE * MINUTE } }],
    ["a waiting agent", { agent: { state: "waiting" as const, atMs: NOW - IDLE * MINUTE } }],
    ["an admin workspace", { w: workspace({ admin: { since: "2026-12-01T00:00:00Z" } }) }],
    ["an iceboxed workspace", { w: workspace({ iceboxed: { since: "2026-12-01T00:00:00Z" } }) }],
    ["a review environment", { w: workspace({ review: { slug: "o/r", pr: 1, status: ReviewStatus.Ready, since: "2026-12-01T00:00:00Z" } }) }],
    ["a workspace being removed", { w: workspace({ removing: { since: new Date(NOW).toISOString() } }) }],
  ])("%s stays", (_, over) => {
    expect(expiryDue({ w: workspace(), live: true, agent: resting, focused: false, ...over }, NOW, IDLE)).toBe(false);
  });
});

describe("state", () => {
  test("a local review mark is a valid record, a bad one is a fault", () => {
    expect(workspaceFault(workspace())).toBeUndefined();
    expect(workspaceFault(JSON.parse(JSON.stringify({ ...workspace(), localReview: { summary: 3 } })))).toContain("localReview");
  });

  test("risk marks are part of the record, and a bad one is a fault", () => {
    expect(workspaceFault(workspace({ localReview: { ...mark, risks: [{ repo: "app", file: "a.ts", lines: [3, 9], why: "core" }] } }))).toBeUndefined();
    expect(workspaceFault(JSON.parse(JSON.stringify(workspace({ localReview: { ...mark, risks: [{ repo: "app", file: "a.ts", lines: [9, 3], why: "core" }] } }))))).toContain("risks");
    expect(workspaceFault(JSON.parse(JSON.stringify({ ...workspace(), localReview: { ...mark, risks: [{ file: "a.ts" }] } })))).toContain("risks");
  });
});

describe("localReviewRows", () => {
  test("lists only workspaces iceboxed for local review when none is live, newest first", () => {
    const state = stateOf({
      older: workspace({ iceboxed: { since: "2026-12-10T00:00:00Z", reason: IceboxReason.LocalReview } }),
      newer: workspace({ iceboxed: { since: "2026-12-11T00:00:00Z", reason: IceboxReason.LocalReview }, localReview: { ...mark, summary: "newer work" } }),
      frozen: workspace({ iceboxed: { since: "2026-12-11T00:00:00Z", reason: IceboxReason.Frozen } }),
      live: workspace(),
    });

    expect(localReviewRows(state, () => {}, () => false)).toEqual([
      { ws: "newer", summary: "newer work", since: "2026-12-11T00:00:00Z", claims: ["app:feat/1-x"], iceboxed: true, risks: [] },
      { ws: "older", summary: mark.summary, since: "2026-12-10T00:00:00Z", claims: ["app:feat/1-x"], iceboxed: true, risks: [] },
    ]);
  });

  test("a live mark is listed too, open, with its risk marks; a frozen workspace never is", () => {
    const risks = [{ repo: "app", file: "a.ts", why: "core" }];

    const state = stateOf({
      live: workspace({ localReview: { ...mark, risks } }),
      frozen: workspace({ iceboxed: { since: "2026-12-11T00:00:00Z", reason: IceboxReason.Frozen } }),
    });

    expect(localReviewRows(state, () => {}, () => true)).toEqual([{ ws: "live", summary: mark.summary, since: mark.at, claims: ["app:feat/1-x"], iceboxed: false, risks }]);
  });
});

describe("badge", () => {
  test("one icon per workspace awaiting review", () => {
    expect(localReviewBadgeOf(2).icons).toHaveLength(2);
    expect(localReviewBadgeOf(0).icons).toEqual([]);
  });
});