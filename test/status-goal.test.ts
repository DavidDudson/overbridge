import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { JsonObject } from "../src/json";
import { seedState } from "./helpers/seed-state";
import { readAgentDetail } from "../src/agent-state";
import { SECTION_STEP, sectionStep, Stage, STAGES } from "../src/progress";
import { actionOf, Goal, goalOf } from "../src/status-goal";
import { promptFor, type Trigger, TriggerKind } from "../src/watch";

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

describe("the card reads goal and action from the state file", () => {
  const seed = (record: JsonObject) => seedState(meta, "w", { state: "busy", at: 1000, since: 1000, ...record });

  test("a goal, a call and its start read back; a record without them has none", () => {
    seed({ goal: "resolving feedback", action: "Read", actionSince: 1100 });
    expect(readAgentDetail("w", 1200)).toMatchObject({ state: "busy", goal: "resolving feedback", action: "Read", actionSince: 1100 });
    seed({ goal: "resolving feedback" });
    expect(readAgentDetail("w", 1400)?.action).toBeUndefined();
    seed({});
    expect(readAgentDetail("w", 1400)?.goal).toBeUndefined();
  });

  test("every goal reads back from the state file unchanged", () => {
    for (const goal of Object.values(Goal)) {
      seed({ goal });
      expect(readAgentDetail("w", 1100)?.goal).toBe(goal);
    }
  });

  test("a call whose end never came drops off the card after half an hour", () => {
    seed({ state: "waiting", action: "Bash:sleep", actionSince: 1000 });
    expect(readAgentDetail("w", 1000 + 29 * 60_000)?.action).toBe("Bash:sleep");
    expect(readAgentDetail("w", 1000 + 31 * 60_000)?.action).toBeUndefined();
  });
});
