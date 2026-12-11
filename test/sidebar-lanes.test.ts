import { describe, expect, test } from "bun:test";
import { Finish } from "../src/finish";
import { type Entry, entryLines, Lane, laneOf, Section, sortEntries, stateText, WAITING_GLYPH, wantsYou, withWaitingGlyph } from "../src/sidebar";
import { clearTooling, isCheckCommand, markTooling, readTooling } from "../src/agent-state";
import { recordHook } from "../src/agent-hook";
import { AgentKind } from "../src/agent-kind";
import { checksOf } from "../src/sidebar";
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

  test("a resting card awaiting local review has its own lane, not needs you; once its agent works again it is working", () => {
    const review = card("r", { state: "done", section: Section.LocalReview, localReview: "adds the lane" });
    expect(laneOf(review)).toBe(Lane.LocalReview);
    expect(wantsYou(review)).toBe(false);
    expect(wantsYou({ ...review, finish: Finish.Stalled })).toBe(false);
    expect(laneOf({ ...review, state: "busy" })).toBe(Lane.Working);
    expect(laneOf({ ...review, state: "waiting" })).toBe(Lane.NeedsYou);
    expect(laneOf({ ...review, fault: "bad record" })).toBe(Lane.NeedsYou);
    expect(plain(entryLines(review, 0, false, 40)).join("\n")).toContain("review: adds the lane");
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

  test("a waiting card gets the hourglass and says waiting with its count", () => {
    const e = withWaitingGlyph(card("a", { state: "busy", checks: { running: 0, waiting: 2 } }));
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

  test("the tooling marker is set and cleared", () => {
    markTooling(metaDir(), "tw");
    expect(readTooling("tw")).toBe(true);
    expect(readTooling("tw", Date.now() + 31 * 60_000)).toBe(false);
    clearTooling(metaDir(), "tw");
    expect(readTooling("tw")).toBe(false);
  });

  test("only a queued check is not tooling", () => {
    expect(isCheckCommand("overbridge check app -- vitest run")).toBe(true);
    expect(isCheckCommand("git status")).toBe(false);
    expect(isCheckCommand("rg 'overbridge check' src")).toBe(false);
    expect(isCheckCommand("CI=1 overbridge check app -- vitest")).toBe(true);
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

describe("tooling marker from the hook", () => {
  const saved = process.env.OVERBRIDGE_NAME;
  const fire = (hook_event_name: string, tool_name = "Bash", command = "git status", tool_use_id = "t1") => recordHook({ hook_event_name, tool_name, tool_use_id, tool_input: { command } }, AgentKind.Claude);

  const restore = () => (saved === undefined ? delete process.env.OVERBRIDGE_NAME : (process.env.OVERBRIDGE_NAME = saved));

  test("a Bash command that is not a check sets it; the matching result, a stop or a prompt clears it", async () => {
    process.env.OVERBRIDGE_NAME = "hk";

    try {
      await fire("PreToolUse");
      expect(readTooling("hk")).toBe(true);
      await fire("PostToolUse", "Read");
      expect(readTooling("hk")).toBe(true);
      await fire("PostToolUse");
      expect(readTooling("hk")).toBe(false);
      await fire("PreToolUse");
      await fire("Stop");
      expect(readTooling("hk")).toBe(false);
    } finally {
      restore();
    }
  });

  test("overlapping Bash calls keep it until the last one ends", async () => {
    process.env.OVERBRIDGE_NAME = "hk3";

    try {
      await fire("PreToolUse", "Bash", "sleep 5", "a");
      await fire("PreToolUse", "Bash", "sleep 9", "b");
      await fire("PostToolUse", "Bash", "sleep 5", "a");
      expect(readTooling("hk3")).toBe(true);
      await fire("PostToolUse", "Bash", "sleep 9", "b");
      expect(readTooling("hk3")).toBe(false);
    } finally {
      restore();
    }
  });

  test("a check, or a tool that is not Bash, leaves it unset", async () => {
    process.env.OVERBRIDGE_NAME = "hk2";

    try {
      await fire("PreToolUse", "Bash", "overbridge check app -- just test");
      await fire("PreToolUse", "Read", "x");
      expect(readTooling("hk2")).toBe(false);
    } finally {
      restore();
    }
  });
});
