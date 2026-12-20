import { describe, expect, test } from "bun:test";
import { CheckExit } from "../src/check-tickets";
import { addWake, EMPTY_WAKE, settleWake, type WakeCheck, type WakeFile, WakeOutcome, wakeOutcomeOf } from "../src/check-wake";

const lint: WakeCheck = { repo: "app", command: "nx run a:lint", stamp: "t1", passDir: "" };
const testCheck: WakeCheck = { repo: "app", command: "nx run a:test --changed origin/main", stamp: "t1", passDir: "" };
const passed = (endedAtMs = 5) => ({ exit: 0, outcome: WakeOutcome.Passed, tail: "", endedAtMs });
const failed = (tail = "boom") => ({ exit: 1, outcome: WakeOutcome.Failed, tail, endedAtMs: 6 });

const pending = (file: WakeFile): number => file.batches.flatMap((b) => b.entries).filter((e) => !e.result).length;
const ready = (file: WakeFile): string[] => file.batches.filter((b) => b.entries.every((e) => e.result)).map((b) => b.id);

describe("the wake file", () => {
  test("a batch collects its checks and is ready once each has a result", () => {
    const file = addWake(addWake(EMPTY_WAKE, "b1", lint, 1), "b1", testCheck, 2);
    expect(file.batches).toHaveLength(1);
    expect(pending(file)).toBe(2);

    const half = settleWake(file, lint, passed());
    expect(ready(half)).toEqual([]);

    const done = settleWake(half, testCheck, failed());
    expect(ready(done)).toEqual(["b1"]);
    expect(pending(done)).toBe(0);
  });

  test("a check is added once per batch, and a later call that also queues it waits for it too", () => {
    const twice = addWake(addWake(EMPTY_WAKE, "b1", lint, 1), "b1", lint, 2);
    expect(twice.batches[0]?.entries).toHaveLength(1);

    const later = addWake(addWake(twice, "b2", lint, 3), "b2", testCheck, 3);
    const half = settleWake(later, testCheck, passed());
    expect(ready(half)).toEqual([]);

    const done = settleWake(half, lint, passed());
    expect(ready(done)).toEqual(["b1", "b2"]);
  });

  test("a check queued again after its result is a new entry", () => {
    const file = addWake(settleWake(addWake(EMPTY_WAKE, "b1", lint, 1), lint, passed()), "b2", lint, 9);
    expect(file.batches.map((b) => b.id)).toEqual(["b1", "b2"]);
  });
});

describe("wakeOutcomeOf", () => {
  test("maps the check queue's exit codes", () => {
    expect(wakeOutcomeOf(0)).toBe(WakeOutcome.Passed);
    expect(wakeOutcomeOf(2)).toBe(WakeOutcome.Failed);
    expect(wakeOutcomeOf(CheckExit.GaveUp)).toBe(WakeOutcome.NotRun);
    expect(wakeOutcomeOf(CheckExit.TimedOut)).toBe(WakeOutcome.TimedOut);
    expect(wakeOutcomeOf(CheckExit.Stalled)).toBe(WakeOutcome.Stalled);
  });
});

describe("a result after the sweep called the run lost", () => {
  test("replaces the lost result, and a second real result changes nothing", () => {
    const lost = settleWake(addWake(EMPTY_WAKE, "b1", lint, 0), lint, { exit: CheckExit.GaveUp, outcome: WakeOutcome.Lost, tail: "", endedAtMs: 1 });
    const first = settleWake(lost, lint, passed(9));
    const second = settleWake(first, lint, { exit: 1, outcome: WakeOutcome.Failed, tail: "x", endedAtMs: 12 });

    expect(lost.batches[0]?.entries[0]?.result?.outcome).toBe(WakeOutcome.Lost);
    expect(first.batches[0]?.entries[0]?.result?.outcome).toBe(WakeOutcome.Passed);
    expect(second).toEqual(first);
  });
});
