import { describe, expect, test } from "bun:test";
import { Finish } from "../src/finish";
import { type Entry, entryHeights, renderSidebar, Section, sortEntries, STALLED_GLYPH, startsLane, wantsYou, WATCHING_GLYPH, watchRows, withFinish, workspacesTitle } from "../src/sidebar";
import type { State } from "../src/state";

const card = (tab: string, over: Partial<Entry> = {}): Entry => ({ tab, section: Section.Workspaces, glyph: "✅", label: tab, ...over });
const plain = (rows: string[]) => rows.map((r) => r.replace(/\x1b\[[0-9;]*m/g, ""));

describe("finish verdicts on cards", () => {
  test("a stalled stop gets the stalled glyph and wants you; a finished one does not", () => {
    const stalled = withFinish(card("a", { state: "done" }), Finish.Stalled);
    const finished = withFinish(card("b", { state: "done" }), Finish.Finished);
    expect([stalled.glyph, wantsYou(stalled)]).toEqual([STALLED_GLYPH, true]);
    expect([finished.glyph, wantsYou(finished)]).toEqual(["✅", false]);
  });

  test("a stop with no verdict yet still wants you; waiting always does", () => {
    expect(wantsYou(card("a", { state: "done" }))).toBe(true);
    expect(wantsYou(card("a", { state: "waiting", section: Section.Watching }))).toBe(true);
  });

  test("a watched workspace that stopped with work left goes back to Workspaces and wants you", () => {
    const back = withFinish(card("w", { state: "done", section: Section.Watching }), Finish.Stalled);
    expect([back.section, back.glyph, wantsYou(back)]).toEqual([Section.Workspaces, STALLED_GLYPH, true]);
  });

  test("a watched workspace at rest shows the watching glyph and never wants you", () => {
    const watched = withFinish(card("w", { state: "done", section: Section.Watching }), Finish.Finished);
    expect([watched.glyph, wantsYou(watched)]).toEqual([WATCHING_GLYPH, false]);
    expect(withFinish(card("w", { state: "busy", section: Section.Watching, glyph: "🔄" }), undefined).glyph).toBe("🔄");
  });

  test("the title counts only the cards that want you", () => {
    const list = [withFinish(card("a", { state: "done" }), Finish.Stalled), withFinish(card("b", { state: "done" }), Finish.Finished), card("w", { state: "done", section: Section.Watching })];
    expect(workspacesTitle(list)).toBe("Workspaces · 1 need you");
  });
});

describe("the Watching group", () => {
  const list = [card("@root", { section: Section.Orchestration }), card("b"), card("w2", { section: Section.Watching }), card("a"), card("w1", { section: Section.Watching })];

  test("sorting puts watched workspaces in their own lane, ahead of the stopped ones", () => {
    expect(sortEntries(list, "alpha").map((e) => e.tab)).toEqual(["@root", "w1", "w2", "a", "b"]);
  });

  test("the first card of each lane carries a header row, in its height and on screen", () => {
    const sorted = sortEntries(list, "alpha");
    expect(sorted.map((_, i) => startsLane(sorted, i))).toEqual([false, true, false, true, false]);
    const heights = entryHeights(sorted, 30);
    expect(heights[1]).toBe(heights[2]! + 1);
    const rows = plain(renderSidebar(sorted, 0, 0, 30, 30, undefined, 0));
    const header = rows.findIndex((r) => r.includes(`${WATCHING_GLYPH} Watching`));
    const b = rows.findIndex((r) => /\s✅ b\s/.test(r));

    expect(b).toBeGreaterThanOrEqual(0);
    expect(header).toBeGreaterThanOrEqual(0);
    expect(header).toBeLessThan(b);
    expect(rows[header + 1]).toContain("w1");
  });

  test("a watched PR whose workspace is gone gets a row under the divider", () => {
    const state: State = {
      version: 1,
      workspaces: { live: { created: "2026-12-01T00:00:00Z", repos: { app: { branch: "b1", pr: 1 } } } },
      watching: {
        "acme/app#1": { repo: "app", slug: "acme/app", branch: "b1", pr: 1, ws: "live", since: "x", noticedAt: "x" },
        "acme/app#2": { repo: "app", slug: "acme/app", branch: "b2", pr: 2, ws: "gone", since: "x", noticedAt: "x", firedFor: "CI failed" },
      },
    };

    expect(plain(watchRows(state, 60)).map((r) => r.trimEnd())).toEqual([`${WATCHING_GLYPH} gone #2 watching · last: CI failed`]);
  });
});
