import { describe, expect, test } from "bun:test";
import { type Entry, entryLines, Lane, laneOf, queueRows, Section, sortEntries, stateText, WAITING_GLYPH, withLane } from "../src/sidebar";
import { isCheckCommand, readTooling, setTooling } from "../src/agent-state";
import { metaDir } from "../src/paths";

const card = (tab: string, over: Partial<Entry> = {}): Entry => ({ tab, section: Section.Workspaces, glyph: "●", label: tab, ...over });
const plain = (rows: string[]) => rows.map((r) => r.replace(/\x1b\[[0-9;]*m/g, ""));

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

  test("a waiting card gets the hourglass and says waiting with its count", () => {
    const e = withLane(card("a", { state: "busy", checks: { running: 0, waiting: 2 } }));
    expect(e.glyph).toBe(WAITING_GLYPH);
    expect(plain(entryLines(e, 0, false, 30)).join("\n")).toContain("waiting 2");
  });

  test("a checking card says checking", () => {
    expect(plain(entryLines(card("a", { state: "busy", checks: { running: 1, waiting: 0 } }), 0, false, 30)).join("\n")).toContain("checking");
  });

  test("a busy card running a non-check command says tooling", () => {
    expect(stateText(card("a", { state: "busy", tooling: true })).text).toStartWith("tooling");
    expect(stateText(card("a", { state: "busy" })).text).toStartWith("working");
  });

  test("the queue rows no longer list the command", () => {
    const t = { pid: 1, ws: "w", repo: "r", command: "just test", queuedAtMs: 0, runPid: 9, runningSinceMs: 0 };
    expect(plain(queueRows({ running: [t], waiting: [] }, 40, 5_000)).join("\n")).not.toContain("just test");
  });

  test("the tooling marker is set and cleared", () => {
    setTooling(metaDir(), "tw", true);
    expect(readTooling("tw")).toBe(true);
    expect(readTooling("tw", Date.now() + 11 * 60_000)).toBe(false);
    setTooling(metaDir(), "tw", false);
    expect(readTooling("tw")).toBe(false);
  });

  test("only a queued check is not tooling", () => {
    expect(isCheckCommand("overbridge check app -- vitest run")).toBe(true);
    expect(isCheckCommand("git status")).toBe(false);
  });
});
