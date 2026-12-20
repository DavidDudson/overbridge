import { describe, expect, test } from "bun:test";
import { mergeability } from "../src/pr-stage";
import { doingOf, watchActivity, wsCells, wsText } from "../src/pr-workspace";
import type { PrRow } from "../src/pr-rows";
import type { WatchEntry } from "../src/state";

const row = (over: Partial<PrRow> = {}): PrRow => ({ repo: "o/r", number: 7, title: "Fix", url: "u7", author: "me", draft: false, updatedAt: "2026-01-01T00:00:00Z", mergeable: "MERGEABLE", mergeState: "CLEAN", ci: "success", decision: "APPROVED", ...over });
const entry = (over: Partial<WatchEntry> = {}): WatchEntry => ({ repo: "r", slug: "o/r", branch: "b", pr: 7, ws: "w1", since: "2026-01-01T00:00:00Z", noticedAt: "2026-01-01T00:00:00Z", ...over });

describe("mergeability", () => {
  test("the merge button shows when checks fail but nothing else blocks it", () => {
    expect(mergeability(row())).toEqual({ ok: true, label: "yes" });
    expect(mergeability(row({ ci: "failure", mergeState: "UNSTABLE" }))).toEqual({ ok: true, label: "yes CI✗" });
    expect(mergeability(row({ ci: "pending" })).ok).toBe(true);
  });

  test("conflicts, drafts, behind and blocked do not", () => {
    expect(mergeability(row({ mergeable: "CONFLICTING", mergeState: "DIRTY" })).label).toBe("conflict");
    expect(mergeability(row({ draft: true, mergeState: "DRAFT" })).label).toBe("draft");
    expect(mergeability(row({ mergeState: "BEHIND" })).label).toBe("behind");
    expect(mergeability(row({ mergeState: "BLOCKED", decision: "REVIEW_REQUIRED" })).label).toBe("review");
    expect(mergeability(row({ mergeState: "BLOCKED", decision: "CHANGES_REQUESTED" })).label).toBe("changes");
    expect(mergeability(row({ mergeState: undefined })).ok).toBe(false);
  });
});

describe("workspace cells", () => {
  const facts = (watching: Record<string, WatchEntry> = {}) => ({
    claims: [{ ws: "w1", slug: "O/R", prs: new Set([7]), iceboxed: false }],
    watching,
    numbers: new Map([["w1", 3]]),
    exists: (ws: string) => ws === "w1",
    stateOf: () => "busy" as const,
    inWatchTurn: (ws: string) => ws === "w1",
  });

  test("a claim gives the hotkey number and state", () => {
    const cell = wsCells([row()], facts()).get("u7");
    expect(cell).toMatchObject({ ws: "w1", digit: 3, state: "busy", asleep: false, watchTurn: true });
    expect(wsText(cell)).toContain("3");
    expect(wsText(cell)).toContain("busy");
  });

  test("agy has no watch-turn marker, so its trigger turn lasts until the watch enrolls it again", () => {
    const f = { ...facts({ "o/r#7": entry({ firedAt: "2026-01-01T00:10:00Z", turnStartedAt: "2026-01-01T00:00:00Z" }) }), inWatchTurn: () => false, agentOf: () => "agy" };
    expect(wsCells([row()], f).get("u7")?.watchTurn).toBe(true);
    const enrolled = { ...facts({ "o/r#7": entry({ firedAt: "2026-01-01T00:10:00Z", turnStartedAt: "2026-01-01T00:20:00Z" }) }), inWatchTurn: () => false, agentOf: () => "agy" };
    expect(wsCells([row()], enrolled).get("u7")?.watchTurn).toBeUndefined();
  });

  test("a watched PR whose workspace was removed is asleep; a PR nobody holds has no cell", () => {
    const f = { ...facts({ "o/r#8": entry({ pr: 8, ws: "gone" }) }), claims: [] };
    expect(wsText(wsCells([row({ number: 8, url: "u8" })], f).get("u8"))).toBe("asleep");
    expect(wsCells([row()], f).has("u7")).toBe(false);
    expect(wsText(undefined)).toBe("");
  });
});

describe("watch activity", () => {
  test("names what each trigger asks for", () => {
    expect(doingOf("merge conflict")).toBe("resolving conflicts");
    expect(doingOf("CI failed")).toBe("fixing CI");
    expect(doingOf("CodeRabbit reviewed or commented")).toBe("handling feedback");
  });

  test("counts only workspaces at work in a watch turn", () => {
    const busy = { ws: "a", state: "busy" as const, iceboxed: false, asleep: false, watchTurn: true };
    const idle = { ...busy, state: "idle" as const };
    const user = { ...busy, watchTurn: false };
    const fired = { firedAt: "t", firedFor: "merge conflict" };
    expect(watchActivity([{ entry: fired, cell: busy }, { entry: fired, cell: busy }, { entry: fired, cell: idle }, { entry: { firedAt: "t", firedFor: "CI failed" }, cell: busy }])).toBe("2 resolving conflicts, 1 fixing CI");
    // a prompt the user typed after the trigger's turn finished is not the trigger's work, even before the watch enrolls again
    expect(watchActivity([{ entry: fired, cell: user }])).toBe("");
    expect(watchActivity([])).toBe("");
  });
});

