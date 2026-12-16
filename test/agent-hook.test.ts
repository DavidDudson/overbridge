import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { claimRefresh, EVENT_STATE, recordState, REFRESH_AFTER_MS } from "../src/agent-hook";
import { AGENT_STATES, agentStatePath, EndReason, endedForGood, readAgentState, sessionEndedForGood, STALE_MS } from "../src/agent-state";

let tmp: string;
let meta: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

const stateOf = (ws: string) => JSON.parse(readFileSync(agentStatePath(meta, ws), "utf8"));

beforeEach(() => {
  // the hook resolves real paths, and macOS's tmpdir() is a symlink (/var -> /private/var)
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-hook-")));
  meta = join(tmp, ".overbridge");
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
});

describe("event mapping", () => {
  test("every mapped state is a known state", () => {
    for (const state of Object.values(EVENT_STATE)) expect(AGENT_STATES).toContain(state);
  });

  test("turn start and tool use are busy; stop is done; a prompt waits; session bounds", () => {
    expect(EVENT_STATE).toMatchObject({
      SessionStart: "idle",
      UserPromptSubmit: "busy",
      PostToolUse: "busy",
      Notification: "waiting",
      Stop: "done",
      SessionEnd: "end",
    });
  });
});

describe("recordState", () => {
  test("writes state and time", () => {
    recordState(meta, "w1", "busy", 1000);
    expect(stateOf("w1")).toEqual({ state: "busy", at: 1000, since: 1000 });
  });

  test("an unchanged state is not rewritten right away, but a change or a later call is", () => {
    recordState(meta, "w1", "busy", 1000);
    recordState(meta, "w1", "busy", 1500);
    expect(stateOf("w1").at).toBe(1000);
    recordState(meta, "w1", "done", 1600);
    expect(stateOf("w1")).toEqual({ state: "done", at: 1600, since: 1600 });
    recordState(meta, "w1", "done", 9000);
    expect(stateOf("w1").at).toBe(9000);
  });

  test("replaces an unreadable file", () => {
    mkdirSync(join(meta, "agent"), { recursive: true });
    writeFileSync(agentStatePath(meta, "w1"), "garbage");
    recordState(meta, "w1", "idle", 5);
    expect(stateOf("w1").state).toBe("idle");
  });
});

describe("stale expiry", () => {
  const put = (state: string, at: number) => {
    mkdirSync(join(meta, "agent"), { recursive: true });
    writeFileSync(agentStatePath(meta, "w1"), JSON.stringify({ state, at }));
  };

  test("busy expires after minutes, the rest after a day", () => {
    const now = 10_000_000_000;
    put("busy", now - STALE_MS.busy + 1);
    expect(readAgentState("w1", now)).toBe("busy");
    put("busy", now - STALE_MS.busy - 1);
    expect(readAgentState("w1", now)).toBeUndefined();
    put("done", now - 3600_000);
    expect(readAgentState("w1", now)).toBe("done");
    put("done", now - STALE_MS.done - 1);
    expect(readAgentState("w1", now)).toBeUndefined();
  });

  test("an ended session never goes stale", () => {
    const now = 10_000_000_000;
    put("end", now - 30 * 24 * 3600_000);
    expect(readAgentState("w1", now)).toBe("end");
  });
});

describe("session end reasons", () => {
  const putEnd = (reason?: string) => {
    mkdirSync(join(meta, "agent"), { recursive: true });
    writeFileSync(agentStatePath(meta, "w1"), JSON.stringify(reason ? { state: "end", at: Date.now(), reason } : { state: "end", at: Date.now() }));
  };

  test("only a deliberate exit counts as ended for good", () => {
    expect(endedForGood(EndReason.PromptInputExit)).toBe(true);
    [EndReason.Other, EndReason.Logout, EndReason.Clear, EndReason.Resume, undefined].forEach((reason) => expect(endedForGood(reason)).toBe(false));
  });

  test("reads the recorded reason", () => {
    putEnd(EndReason.PromptInputExit);
    expect(sessionEndedForGood("w1")).toBe(true);
    putEnd(EndReason.Other);
    expect(sessionEndedForGood("w1")).toBe(false);
    putEnd();
    expect(sessionEndedForGood("w1")).toBe(false);
  });

  test("recordState writes the reason with end", () => {
    recordState(meta, "w1", "end", 1000, [], EndReason.PromptInputExit);
    expect(stateOf("w1")).toEqual({ state: "end", at: 1000, since: 1000, reason: EndReason.PromptInputExit });
  });
});

describe("claimRefresh", () => {
  const touch = (path: string, ageMs: number, now: number) => {
    mkdirSync(join(meta, "top"), { recursive: true });
    writeFileSync(path, "{}");
    utimesSync(path, (now - ageMs) / 1000, (now - ageMs) / 1000);
  };

  test("claims when there is no cache, once", () => {
    const now = Date.now();
    expect(claimRefresh(meta, "w1", now)).toBe(true);
    expect(claimRefresh(meta, "w1", now + 1000)).toBe(false);
  });

  test("a fresh cache needs no refresh, a stale one does", () => {
    const now = Date.now();
    touch(join(meta, "top", "w1.json"), REFRESH_AFTER_MS - 5_000, now);
    expect(claimRefresh(meta, "w1", now)).toBe(false);
    touch(join(meta, "top", "w1.json"), REFRESH_AFTER_MS + 5_000, now);
    expect(claimRefresh(meta, "w1", now)).toBe(true);
  });

  test("a stale lock is claimed again", () => {
    const now = Date.now();
    touch(join(meta, "top", "w1.refresh"), 60_000, now);
    expect(claimRefresh(meta, "w1", now)).toBe(true);
  });
});
