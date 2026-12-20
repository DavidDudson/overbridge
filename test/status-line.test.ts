import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { JsonObject } from "../src/json";
import { seedState } from "./helpers/seed-state";
import { readAgentDetail } from "../src/agent-state";
import { SECTION_STEP, sectionStep, Stage, STAGES } from "../src/progress";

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
    for (const goal of ["resolving feedback", "resolving conflicts", "fixing CI", "reviewing", "shipping"]) {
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
