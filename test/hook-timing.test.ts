import { describe, expect, test } from "bun:test";
import type { HistoryRecord, HistoryStore, HookRecord } from "../src/history";
import { NO_TIMER, recordHookTiming, startHookTimer, type TimerClock } from "../src/hook-timing";

const clockAt = (times: number[]): TimerClock => {
  let i = 0;

  return { sinceStart: () => times[Math.min(i++, times.length - 1)]!, now: () => 1_000_000 };
};

describe("startHookTimer", () => {
  test("boot is the time before the timer started, and ms the time at the end", () => {
    // boot, stage start, stage end, finish
    const timer = startHookTimer("guard", clockAt([120, 130, 150, 180]));
    timer.run("rules", () => 1);
    const r = timer.finish("ok");

    expect(r).toMatchObject({ kind: "hook", at: 1_000_000, hook: "guard", event: "", boot: 120, ms: 180, stages: { rules: 20 }, outcome: "ok" });
  });

  test("the record names the implementation, ts unless told otherwise", () => {
    expect(startHookTimer("hook", clockAt([0, 1])).finish("ok").impl).toBe("ts");
    expect(startHookTimer("hook", clockAt([0, 1]), "rust").finish("ok").impl).toBe("rust");
  });

  test("a stage that runs twice adds up, and one that throws is still timed", () => {
    const timer = startHookTimer("hook", clockAt([0, 0, 10, 10, 15, 15, 20, 30]));
    timer.run("state", () => 1);
    expect(() => timer.run("state", () => { throw new Error("x"); })).toThrow("x");
    timer.run("other", () => 1);

    expect(timer.finish("error").stages).toEqual({ state: 15, other: 5 });
  });

  test("a promise is timed until it settles", async () => {
    const timer = startHookTimer("hook", clockAt([0, 10, 90, 100]));
    const value = await timer.run("server", async () => "done");

    expect(value).toBe("done");
    expect(timer.finish("ok").stages.server).toBe(80);
  });

  test("a promise that rejects is timed once and the rejection reaches the caller", async () => {
    const timer = startHookTimer("hook", clockAt([0, 10, 70, 100]));

    await expect(timer.run("stdin", async () => { throw new Error("bad"); })).rejects.toThrow("bad");
    expect(timer.finish("error").stages.stdin).toBe(60);
  });

  test("the payload names the event and the tool", () => {
    const timer = startHookTimer("guard", clockAt([0, 5]));
    timer.payload("PreToolUse", "Bash");

    expect(timer.finish("block")).toMatchObject({ event: "PreToolUse", tool: "Bash", outcome: "block" });
  });
});

describe("NO_TIMER", () => {
  test("runs the function and keeps nothing", () => {
    expect(NO_TIMER.run("x", () => 7)).toBe(7);
  });
});

describe("recordHookTiming", () => {
  const record: HookRecord = { kind: "hook", at: 1, hook: "guard", event: "PreToolUse", ms: 5, boot: 2, stages: {}, outcome: "ok" };

  const store = (into: HistoryRecord[]): HistoryStore => ({ append: (_ws, r) => void into.push(r), read: () => into, workspaces: () => [] });

  test("appends to the workspace's file", () => {
    const into: HistoryRecord[] = [];
    recordHookTiming("ws", record, () => store(into));

    expect(into).toEqual([record]);
  });

  test("writes nothing without a workspace", () => {
    const into: HistoryRecord[] = [];
    recordHookTiming(undefined, record, () => store(into));

    expect(into).toEqual([]);
  });

  test("a store that throws never reaches the caller", () => {
    expect(() => recordHookTiming("ws", record, () => { throw new Error("disk full"); })).not.toThrow();
  });
});
