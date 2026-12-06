import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { activityFor, nextState, recordState } from "../src/agent-hook";
import { readAgentDetail } from "../src/agent-state";
import { Cell, progressOf, SECTION_STEP, sectionStep, Stage, STAGES } from "../src/progress";
import { type Entry, entryLines, Section, stateText } from "../src/sidebar";
import { actionOf, Goal, goalOf } from "../src/status-goal";
import { promptFor, type Trigger, TriggerKind } from "../src/watch";
import { textWidth } from "../src/term";

let tmp: string;
let meta: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-goal-"));
  meta = join(tmp, ".overbridge");
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
});

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");
const card = (over: Partial<Entry> = {}): Entry => ({ tab: "w", section: Section.Workspaces, glyph: "·", label: "w", ...over });
const now = 10_000_000;

describe("goalOf", () => {
  test("slash commands, plain or with a plugin prefix", () => {
    expect(goalOf("/resolve-feedback https://x/pull/1")).toBe(Goal.Feedback);
    expect(goalOf("/overbridge:resolve-feedback")).toBe(Goal.Feedback);
    expect(goalOf("/merge-main")).toBe(Goal.Conflicts);
    expect(goalOf("/overbridge:ship-pr")).toBe(Goal.Ship);
    expect(goalOf("/overbridge-review:mob-review")).toBe(Goal.Review);
    expect(goalOf("<command-name>/overbridge:review-pr</command-name>")).toBe(Goal.Review);
  });

  test("the watch's tasks: feedback and conflicts by their command, anything else is CI", () => {
    const trigger = (kind: Trigger["kind"], why: string): Trigger => ({ key: "k", kind, why });
    expect(goalOf(promptFor([trigger(TriggerKind.Feedback, "review comments")], "u"))).toBe(Goal.Feedback);
    expect(goalOf(promptFor([trigger(TriggerKind.Conflict, "conflict")], "u"))).toBe(Goal.Conflicts);
    expect(goalOf(promptFor([trigger(TriggerKind.Ci, "CI failed")], "u"))).toBe(Goal.Ci);
  });

  test("a feedback task that also names a watch marker stays feedback (the command beats the marker)", () => {
    expect(goalOf("/resolve-feedback u (overbridge watch: CI failed on u)")).toBe(Goal.Feedback);
  });

  test("an ordinary prompt has none", () => {
    expect(goalOf("please fix the bug, then /merge-main")).toBeUndefined();
    expect(goalOf("")).toBeUndefined();
    expect(goalOf(undefined)).toBeUndefined();
  });
});

describe("actionOf", () => {
  test("a tool is its name; a skill, an mcp tool and Bash say more", () => {
    expect(actionOf("Read")).toBe("Read");
    expect(actionOf("Edit")).toBe("Edit");
    expect(actionOf("REPL")).toBe("REPL");
    expect(actionOf("Skill", { skill: "overbridge:ship-pr" })).toBe("Skill:overbridge-ship-pr");
    expect(actionOf("mcp__overbridge__status")).toBe("mcp:status");
    expect(actionOf("Bash", { command: "git status" })).toBe("Bash:git");
    expect(actionOf("Bash", { command: "cd x && rg foo" })).toBe("Bash:rg");
    expect(actionOf(undefined)).toBeUndefined();
  });

  test("a check is named by what it runs", () => {
    expect(actionOf("Bash", { command: "overbridge check app -- vitest run a.ts", isCheck: true })).toStartWith("checking:");
    expect(actionOf("Bash", { command: "overbridge check app -- pnpm lint", isCheck: true })).toBe("checking:lint");
  });

  test("a label is safe to store: no spaces or control characters, bounded", () => {
    expect(actionOf("We ird\x1b[31m")).toMatch(/^[\w.:-]+$/);
    expect(actionOf("x".repeat(200))!.length).toBeLessThanOrEqual(40);
  });
});

describe("sectionStep", () => {
  test("every stage has one, and a mergeable bar is land:ready", () => {
    for (const s of STAGES) expect(SECTION_STEP[s]).toHaveLength(2);
    expect(sectionStep({ current: Stage.CheckFix, mergeable: false })).toEqual({ section: "check", step: "fix" });
    expect(sectionStep({ current: Stage.Ci, mergeable: true })).toEqual({ section: "land", step: "ready" });
  });
});

describe("the hook records goal and action", () => {
  const prompt = (t: number, text: string) => recordState(meta, "w", "busy", t, [], undefined, undefined, activityFor("UserPromptSubmit", { prompt: text }));
  const pre = (t: number, tool: string, command?: string) => recordState(meta, "w", "busy", t, [], undefined, undefined, activityFor("PreToolUse", { tool_name: tool, tool_input: command ? { command } : {} }));
  const post = (t: number) => recordState(meta, "w", "busy", t, [], undefined, undefined, activityFor("PostToolUse", { tool_name: "Read" }));

  test("a prompt sets the goal, a call its action and start; the end of the call clears only the action", () => {
    prompt(1000, "/resolve-feedback u");
    pre(1100, "Read");
    expect(readAgentDetail("w", 1200)).toMatchObject({ state: "busy", goal: "resolving feedback", action: "Read", actionSince: 1100, since: 1000 });
    post(1300);
    const after = readAgentDetail("w", 1400);
    expect(after?.goal).toBe("resolving feedback");
    expect(after?.action).toBeUndefined();
  });

  test("each call restarts the call timer, even the same tool twice within the rewrite window", () => {
    pre(1000, "Read");
    pre(1500, "Read");
    expect(readAgentDetail("w", 1600)?.actionSince).toBe(1500);
  });

  test("a prompt with no goal clears the last one; a stop clears both", () => {
    prompt(1000, "/merge-main");
    prompt(5000, "carry on");
    expect(readAgentDetail("w", 5100)?.goal).toBeUndefined();
    prompt(6000, "/merge-main");
    pre(6100, "Edit");
    recordState(meta, "w", "done", 7000);
    expect(readAgentDetail("w", 7100)).toMatchObject({ state: "done" });
    expect(readAgentDetail("w", 7100)?.goal).toBeUndefined();
    expect(readAgentDetail("w", 7100)?.action).toBeUndefined();
  });

  test("a wait keeps the goal and the call it is blocked on", () => {
    prompt(1000, "/ship-pr");
    pre(1100, "Bash", "git push");
    recordState(meta, "w", "waiting", 1200, [], undefined, "Bash");
    expect(readAgentDetail("w", 1300)).toMatchObject({ state: "waiting", goal: "shipping", action: "Bash:git" });
  });

  test("every goal reads back from the state file unchanged", () => {
    for (const goal of Object.values(Goal)) {
      recordState(meta, "w", "busy", 1000, [], undefined, undefined, { goal });
      expect(readAgentDetail("w", 1100)?.goal).toBe(goal);
      recordState(meta, "w", "done", 1200);
    }
  });

  test("a tool starting while the card waits on the user leaves the wait alone", () => {
    expect(nextState("PreToolUse", undefined, "waiting")).toBeUndefined();
    expect(nextState("PreToolUse", undefined, "busy")).toBe("busy");
  });

  test("a call whose end never came drops off the card after half an hour", () => {
    pre(1000, "Bash", "sleep 1");
    recordState(meta, "w", "waiting", 1000);
    expect(readAgentDetail("w", 1000 + 29 * 60_000)?.action).toBe("Bash:sleep");
    expect(readAgentDetail("w", 1000 + 31 * 60_000)?.action).toBeUndefined();
  });
});

describe("the status line", () => {
  const busy = (over: Partial<Entry> = {}) => card({ state: "busy", since: now - 90_000, ...over });

  const progress = (current: Stage) => {
    const base = progressOf({ local: {}, merged: false, busy: true });

    return { ...base, current, cells: { ...base.cells, [current]: Cell.Running } };
  };

  test("section:step:action from the stage and the running call", () => {
    expect(stateText(busy({ progress: progress(Stage.CheckFix), action: "Edit" }), now).text).toBe("check:fix:Edit");
    expect(stateText(busy({ progress: progress(Stage.Ci) }), now).text).toBe("ci:run");
    expect(stateText(busy({ action: "Read" }), now).text).toBe("working:Read");
  });

  test("an explicit goal beats the inferred section and keeps the step and action", () => {
    expect(stateText(busy({ goal: "resolving feedback", progress: progress(Stage.AiFix), action: "Edit" }), now).text).toBe("resolving feedback:fix:Edit");
    expect(stateText(busy({ goal: "fixing CI", progress: progress(Stage.Implement) }), now).text).toBe("fixing CI:code");
    expect(stateText(busy({ goal: "reviewing" }), now).text).toBe("reviewing");
  });

  test("the timer runs from the call while one runs, else from the turn", () => {
    expect(stateText(busy({ action: "Read", actionSince: now - 7_000 }), now).time).toBe("7s");
    expect(stateText(busy(), now).time).toBe("1m30s");
  });

  test("the bar leads, then the time, then the words, then the task", () => {
    const e = busy({ progress: progress(Stage.Check), action: "Read", actionSince: Date.now() - 3_000, task: "local check" });
    const row = strip(entryLines(e, 0, false, 80).at(-1)!).trim();

    expect(row).toMatch(/^[■□▪│]+ \d+s check:run:Read local check$/);
  });

  test("narrow widths cut from the right: task, then action, then step; the bar and time stay", () => {
    const e = busy({ progress: progress(Stage.Check), action: "Read", actionSince: Date.now() - 3_000, task: "local check" });
    const rowAt = (w: number) => strip(entryLines(e, 0, false, w).at(-1)!).trimEnd();

    for (const w of [28, 32, 40, 60]) {
      const row = rowAt(w);
      expect(textWidth(row)).toBeLessThanOrEqual(w);
      expect(row).toMatch(/^\s*[■□▪│]+ \d+s/);
    }

    expect(rowAt(40)).not.toContain("local check");
    expect(rowAt(60)).toContain("local check");
  });

  test("the bar keeps its colours when fitting cuts it", () => {
    const e = busy({ progress: progress(Stage.Check), action: "Read" });
    const row = entryLines(e, 0, false, 12).at(-1)!;

    expect(row).toContain("\x1b[");
    expect(strip(row)).toContain("■");
  });
});
