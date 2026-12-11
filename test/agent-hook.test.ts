import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { JsonObject } from "../src/json";
import { claimRefresh, COMPACT_RESTART_REASON, EVENT_STATE, markCompact, recordState, REFRESH_AFTER_MS } from "../src/agent-hook";
import { ASK_TOOL_REASON } from "../src/ask-rule";
import { AGENT_STATES, agentStatePath, turnPath, EndReason, endedForGood, readAgentState, sessionEndedForGood, STALE_MS } from "../src/agent-state";

const CLI = join(import.meta.dir, "..", "src", "cli.ts");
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

interface HookExtra {
  tool_name?: string;
  source?: string;
}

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

describe("overbridge hook", () => {
  const hook = (input: string, name: string | undefined, extra: Record<string, string> = {}) => {
    const p = Bun.spawnSync({
      cmd: [process.execPath, CLI, "hook"],
      env: { ...process.env, OVERBRIDGE_ROOT: tmp, OVERBRIDGE_NAME: name ?? "", OVERBRIDGE_SELF: "true", ...extra },
      stdin: Buffer.from(input),
      stdout: "pipe",
      stderr: "pipe",
    });

    return { code: p.exitCode, out: p.stdout.toString(), err: p.stderr.toString() };
  };

  test("records the state for the bound workspace and stays silent", () => {
    const r = hook(JSON.stringify({ hook_event_name: "UserPromptSubmit" }), "w1");
    expect(r).toEqual({ code: 0, out: "", err: "" });
    expect(stateOf("w1").state).toBe("busy");
  });

  test("a prompt the watch typed marks the turn, and the next prompt clears it", () => {
    const send = (prompt: string) => hook(JSON.stringify({ hook_event_name: "UserPromptSubmit", prompt }), "w1");
    const marker = join(meta, "agent", "w1.watch-turn");

    send("/resolve-feedback https://github.com/o/r/pull/1 (overbridge watch: review)");
    expect(existsSync(marker)).toBe(true);
    send("thanks");
    expect(existsSync(marker)).toBe(false);
  });

  test("a turn's origin is recorded for requests: a typed prompt is clean, a watch task and a GitHub read taint it", () => {
    const origin = () => JSON.parse(readFileSync(join(meta, "agent", "w1.origin.json"), "utf8"));

    hook(JSON.stringify({ hook_event_name: "UserPromptSubmit", prompt: "fix it", session_id: "s1" }), "w1");
    expect(origin()).toMatchObject({ taint: [], session: "s1" });
    const turn = origin().turn;

    hook(JSON.stringify({ hook_event_name: "PostToolUse", tool_name: "Bash", tool_input: { command: "gh issue view 5" } }), "w1");
    expect(origin().turn).toBe(turn);
    expect(origin().taint).toHaveLength(1);
    hook(JSON.stringify({ hook_event_name: "UserPromptSubmit", prompt: "overbridge watch: CI failed" }), "w1");
    expect(origin().turn).not.toBe(turn);
    expect(origin().taint[0]).toContain("watch");
    hook(JSON.stringify({ hook_event_name: "UserPromptSubmit", prompt: "thanks" }), "w1");
    expect(origin().taint).toEqual([]);
  });

  test("a failed Read of a missing file gets a hint with the nearest file; other failures and a switch-off get none", () => {
    mkdirSync(join(tmp, "w1", "repo", "src"), { recursive: true });
    writeFileSync(join(tmp, "w1", "repo", ".git"), "gitdir: x");
    writeFileSync(join(tmp, "w1", "repo", "src", "guard.ts"), "");
    const fail = (tool: string, error: string, file_path: string) => JSON.stringify({ hook_event_name: "PostToolUseFailure", tool_name: tool, tool_input: { file_path }, error, cwd: join(tmp, "w1") });
    const missing = join(tmp, "w1", "repo", "src", "gaurd.ts");
    const r = hook(fail("Read", "File does not exist.", missing), "w1");

    expect(JSON.parse(r.out).hookSpecificOutput).toMatchObject({ hookEventName: "PostToolUseFailure" });
    expect(JSON.parse(r.out).hookSpecificOutput.additionalContext).toContain(join(tmp, "w1", "repo", "src", "guard.ts"));
    expect(hook(fail("Bash", "File does not exist.", missing), "w1").out).toBe("");
    expect(hook(fail("Read", "permission denied", missing), "w1").out).toBe("");
    expect(hook(fail("Read", "File does not exist.", missing), "w1", { OVERBRIDGE_NO_MISSING_HINT: "1" }).out).toBe("");
  });

  const agyHook = (payload: JsonObject) => {
    const p = Bun.spawnSync({
      cmd: [process.execPath, CLI, "hook", "--agy"],
      env: { ...process.env, OVERBRIDGE_ROOT: tmp, OVERBRIDGE_NAME: "w1", OVERBRIDGE_SELF: "true" },
      stdin: Buffer.from(JSON.stringify(payload)),
      stdout: "pipe",
      stderr: "pipe",
    });

    return { code: p.exitCode, out: JSON.parse(p.stdout.toString()) };
  };

  test("under agy, always answers with JSON and records the translated event", () => {
    expect(agyHook({ hookEventName: "PreInvocation", invocationNum: 1 })).toEqual({ code: 0, out: {} });
    expect(stateOf("w1").state).toBe("busy");
  });

  test("under agy, a stop right after an auto-compact answers continue, not block", () => {
    markCompact(meta, "w1");
    expect(agyHook({ hookEventName: "Stop" }).out).toEqual({ decision: "continue", reason: COMPACT_RESTART_REASON });
  });

  test("an unbound session writes nothing", () => {
    for (const hook_event_name of ["Stop", "UserPromptSubmit", "PreCompact"]) expect(hook(JSON.stringify({ hook_event_name }), undefined).code).toBe(0);
    expect(existsSync(join(meta, "agent"))).toBe(false);
  });

  test("an unlisted event leaves the state alone and notes a compaction in the turn summary", () => {
    expect(hook(JSON.stringify({ hook_event_name: "PreCompact" }), "w2").code).toBe(0);
    expect(existsSync(agentStatePath(meta, "w2"))).toBe(false);
    expect(existsSync(turnPath(meta, "w2"))).toBe(true);
  });

  test("the receipt survives a resume and is dropped by a clear, through the hook", () => {
    const send = (hook_event_name: string, extra: HookExtra = {}) => hook(JSON.stringify({ hook_event_name, ...extra }), "w4");
    send("UserPromptSubmit");
    send("PostToolUseFailure", { tool_name: "Bash" });
    send("Stop");
    send("SessionStart", { source: "resume" });
    const kept = JSON.parse(readFileSync(turnPath(meta, "w4"), "utf8"));
    expect([kept.errors, Number.isFinite(kept.endedAt)]).toEqual([1, true]);
    send("SessionStart", { source: "clear" });
    expect(existsSync(turnPath(meta, "w4"))).toBe(false);
  });

  test("an edit tool call counts toward the turn receipt; other tool calls write nothing", () => {
    hook(JSON.stringify({ hook_event_name: "PostToolUse", tool_name: "Bash" }), "w3");
    expect(existsSync(turnPath(meta, "w3"))).toBe(false);
    hook(JSON.stringify({ hook_event_name: "PostToolUse", tool_name: "Edit" }), "w3");
    expect(JSON.parse(readFileSync(turnPath(meta, "w3"), "utf8")).edits).toBe(1);
  });

  test("a Bash command that only reads a file gets Read advice as context, never a block", () => {
    const post = (command: string, stdout = "") => hook(JSON.stringify({ hook_event_name: "PostToolUse", tool_name: "Bash", tool_input: { command }, tool_response: { stdout } }), "w5");
    const read = post("sed -n '10,20p' src/a.ts");

    expect(JSON.parse(read.out).hookSpecificOutput).toMatchObject({ hookEventName: "PostToolUse", additionalContext: expect.stringContaining("offset 10, limit 11") });
    expect(JSON.parse(read.out).decision).toBeUndefined();
    expect(post("git log | head -5").out).toBe("");
    expect(post("sed -i 's/a/b/' src/a.ts").out).toBe("");
    post("rg -n foo src/b.ts", "src/b.ts:4:foo");
    expect(JSON.parse(post("sed -n '1,9p' src/b.ts").out).hookSpecificOutput.additionalContext).toContain("rg -n -C");
  });

  test("a command that opens with a cd to the start folder gets advice, a check command too", () => {
    const start = join(tmp, "w6", "repo");

    const post = (command: string, extra: Record<string, string> = {}) =>
      hook(JSON.stringify({ hook_event_name: "PostToolUse", tool_name: "Bash", tool_input: { command }, tool_response: { stdout: "" } }), "w6", { CLAUDE_PROJECT_DIR: start, ...extra });

    expect(JSON.parse(post(`cd '${start}/' && git status`).out).hookSpecificOutput.additionalContext).toContain("start folder");
    expect(JSON.parse(post(`cd ${start} && overbridge check repo -- tsc`).out).hookSpecificOutput.additionalContext).toContain("start folder");
    expect(post(`cd ${join(tmp, "w6", "lib")} && git status`).out).toBe("");
    expect(post(`cd ${start} && git status`, { OVERBRIDGE_NO_CD_NUDGE: "1" }).out).toBe("");
  });

  test("records an orchestration tab's state under its tab name, without a top panel refresh", () => {
    const r = hook(JSON.stringify({ hook_event_name: "Stop" }), undefined, { OVERBRIDGE_TAB: "@root" });
    expect(r).toEqual({ code: 0, out: "", err: "" });
    expect(stateOf("@root").state).toBe("done");
    expect(existsSync(join(meta, "top"))).toBe(false);
  });

  test("a stop on a plain-text question is sent back to ask with the tool, once", () => {
    const file = join(tmp, "transcript.jsonl");
    writeFileSync(file, JSON.stringify({ type: "assistant", message: { role: "assistant", content: [{ type: "text", text: "Open the PR now?" }] } }) + "\n");
    const stop = (extra: Record<string, boolean> = {}) => hook(JSON.stringify({ hook_event_name: "Stop", transcript_path: file, ...extra }), "w1");

    expect(JSON.parse(stop().out)).toEqual({ decision: "block", reason: ASK_TOOL_REASON });
    expect(stateOf("w1").state).toBe("busy");
    expect(stop({ stop_hook_active: true }).out).toBe("");
    expect(stateOf("w1").state).toBe("done");
  });

  test("under agy, a stop on a plain-text question is not sent back: agy has no AskUserQuestion", () => {
    const file = join(tmp, "transcript.jsonl");
    writeFileSync(file, JSON.stringify({ type: "assistant", message: { role: "assistant", content: [{ type: "text", text: "Ship it?" }] } }) + "\n");
    expect(agyHook({ hookEventName: "Stop", transcriptPath: file }).out).toEqual({});
  });

  test("an orchestration tab's plain-text question is not blocked", () => {
    const file = join(tmp, "transcript.jsonl");
    writeFileSync(file, JSON.stringify({ type: "assistant", message: { role: "assistant", content: [{ type: "text", text: "Which repo?" }] } }) + "\n");
    expect(hook(JSON.stringify({ hook_event_name: "Stop", transcript_path: file }), undefined, { OVERBRIDGE_TAB: "@root" }).out).toBe("");
  });

  test("a deliberate exit records end with its reason", () => {
    hook(JSON.stringify({ hook_event_name: "SessionEnd", reason: EndReason.PromptInputExit }), "w1");
    expect(stateOf("w1")).toMatchObject({ state: "end", reason: EndReason.PromptInputExit });
  });

  test("/clear and /resume do not end the workspace's session", () => {
    hook(JSON.stringify({ hook_event_name: "UserPromptSubmit" }), "w1");
    [EndReason.Clear, EndReason.Resume].forEach((reason) => {
      hook(JSON.stringify({ hook_event_name: "SessionEnd", reason }), "w1");
      expect(stateOf("w1").state).toBe("busy");
    });
  });

  test("the idle notification leaves done alone; a permission prompt waits", () => {
    hook(JSON.stringify({ hook_event_name: "Stop" }), "w1");
    hook(JSON.stringify({ hook_event_name: "Notification", notification_type: "idle_prompt", message: "Claude is waiting for your input" }), "w1");
    expect(stateOf("w1").state).toBe("done");
    hook(JSON.stringify({ hook_event_name: "Notification", notification_type: "permission_prompt" }), "w1");
    expect(stateOf("w1").state).toBe("waiting");
  });

  test("subagent start and stop turn done into bg and back; a session boundary clears them", () => {
    hook(JSON.stringify({ hook_event_name: "Stop" }), "w1");
    hook(JSON.stringify({ hook_event_name: "SubagentStart", agent_id: "a1" }), "w1");
    expect(readAgentState("w1")).toBe("bg");
    hook(JSON.stringify({ hook_event_name: "SubagentStop", agent_id: "a1" }), "w1");
    expect(readAgentState("w1")).toBe("done");
    hook(JSON.stringify({ hook_event_name: "SubagentStart", agent_id: "a2" }), "w1");
    hook(JSON.stringify({ hook_event_name: "SessionEnd", reason: EndReason.Other }), "w1");
    expect(existsSync(join(meta, "agent", "w1.sub"))).toBe(false);
  });

  test("a compaction keeps running subagents; a fresh start clears them", () => {
    hook(JSON.stringify({ hook_event_name: "SubagentStart", agent_id: "a1" }), "w1");
    hook(JSON.stringify({ hook_event_name: "SessionStart", source: "compact" }), "w1");
    expect(existsSync(join(meta, "agent", "w1.sub", "a1"))).toBe(true);
    hook(JSON.stringify({ hook_event_name: "SessionStart", source: "startup" }), "w1");
    expect(existsSync(join(meta, "agent", "w1.sub"))).toBe(false);
  });

  test("bad input never fails the agent", () => {
    const r = hook("not json", "w1");
    expect(r.code).toBe(0);
    expect(r.err).toBe("");
  });
});
