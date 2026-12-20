import { withCard } from "./helpers/state-card";
import { describe, expect, test } from "bun:test";
import { type Entry, Lane, laneOf, Section, sortEntries } from "../src/sidebar";
import { checksOf } from "../src/sidebar";

const card = (tab: string, over: Partial<Entry> = {}): Entry => withCard({ tab, section: Section.Workspaces, glyph: "●", label: tab, ...over });

describe("lanes", () => {
  test("each card lands in one lane; needs you beats its checks", () => {
    expect(laneOf(card("a", { state: "busy", checks: { running: 0, waiting: 2 } }))).toBe(Lane.Waiting);
    expect(laneOf(card("a", { state: "busy", checks: { running: 1, waiting: 2 } }))).toBe(Lane.Checking);
    expect(laneOf(card("a", { state: "busy", section: Section.Watching }))).toBe(Lane.Watching);
    expect(laneOf(card("a", { state: "busy" }))).toBe(Lane.Working);
    expect(laneOf(card("a", { state: "waiting", checks: { running: 1, waiting: 0 } }))).toBe(Lane.NeedsYou);
    expect(laneOf(card("a", { state: "idle" }))).toBe(Lane.Stopped);
    expect(laneOf(card("@root", { section: Section.Orchestration }))).toBeUndefined();
  });

  test("the local review lane sorts after needs you and before stopped", () => {
    const list = [card("s", { state: "idle" }), card("r", { state: "done", section: Section.LocalReview, localReview: "x" }), card("n", { state: "waiting" })];
    expect(sortEntries(list, "alpha").map((e) => e.tab)).toEqual(["n", "r", "s"]);
  });

  test("sorted in lane order: waiting, checking, watching, working, needs you, stopped", () => {
    const list = [
      card("f", { state: "idle" }),
      card("e", { state: "waiting" }),
      card("d", { state: "busy" }),
      card("c", { state: "busy", section: Section.Watching }),
      card("b", { state: "busy", checks: { running: 1, waiting: 0 } }),
      card("a", { state: "busy", checks: { running: 0, waiting: 1 } }),
    ];

    expect(sortEntries(list, "alpha").map((e) => e.tab)).toEqual(["a", "b", "c", "d", "e", "f"]);
  });

});

describe("checks per workspace", () => {
  const t = (ws: string) => ({ pid: 1, ws, repo: "r", command: "c", queuedAtMs: 0 });

  test("counts each workspace's running and waiting tickets, and none for the rest", () => {
    const queue = { running: [t("a"), t("b")], waiting: [t("a"), t("a")] };
    expect(checksOf(queue, "a")).toEqual({ running: 1, waiting: 2 });
    expect(checksOf(queue, "b")).toEqual({ running: 1, waiting: 0 });
    expect(checksOf(queue, "c")).toBeUndefined();
    expect(checksOf(undefined, "a")).toBeUndefined();
  });
});

