import { progressStub } from "./helpers/progress";
import { withCard } from "./helpers/state-card";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { JsonObject } from "../src/json";
import { seedState } from "./helpers/seed-state";
import { readAgentDetail } from "../src/agent-state";
import { Cell, SECTION_STEP, sectionStep, Stage, STAGES } from "../src/progress";
import { type Entry, entryLines, Section, stateText } from "../src/sidebar";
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
const card = (over: Partial<Entry> = {}): Entry => withCard({ tab: "w", section: Section.Workspaces, glyph: "·", label: "w", ...over });
const now = 10_000_000;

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

describe("the status line", () => {
  const busy = (over: Partial<Entry> = {}) => card({ state: "busy", since: now - 90_000, ...over });

  const progress = (current: Stage) => {
    const before = Array.from({ length: STAGES.indexOf(current) }, () => Cell.Done);

    return progressStub(current, [...before, Cell.Running]);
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
