import { describe, expect, test } from "bun:test";
import { CheckExit } from "../src/check-queue";
import { addWake, EMPTY_WAKE, LOST_AFTER_MS, pendingCount, readyBatches, settleWake, sweepLost, type WakeCheck, type WakeFacts, WakeOutcome, wakeOutcomeOf, wakePrompt, wakeReport, WakeStep, wakeStep, withoutBatches, withoutDelivered } from "../src/check-wake";
import { WATCH_MARKER } from "../src/watch-turn";

const lint: WakeCheck = { repo: "app", command: "nx run a:lint", stamp: "t1", passDir: "" };
const testCheck: WakeCheck = { repo: "app", command: "nx run a:test --changed origin/main", stamp: "t1", passDir: "" };
const passed = (endedAtMs = 5) => ({ exit: 0, outcome: WakeOutcome.Passed, tail: "", endedAtMs });
const failed = (tail = "boom") => ({ exit: 1, outcome: WakeOutcome.Failed, tail, endedAtMs: 6 });

describe("the wake file", () => {
  test("a batch collects its checks and is ready once each has a result", () => {
    const file = addWake(addWake(EMPTY_WAKE, "b1", lint, 1), "b1", testCheck, 2);
    expect(file.batches).toHaveLength(1);
    expect(pendingCount(file)).toBe(2);

    const half = settleWake(file, lint, passed());
    expect(readyBatches(half)).toEqual([]);

    const done = settleWake(half, testCheck, failed());
    expect(readyBatches(done).map((b) => b.id)).toEqual(["b1"]);
    expect(pendingCount(done)).toBe(0);
    expect(withoutBatches(done, ["b1"]).batches).toEqual([]);
  });

  test("a check is added once per batch, and a later call that also queues it waits for it too", () => {
    const twice = addWake(addWake(EMPTY_WAKE, "b1", lint, 1), "b1", lint, 2);
    expect(twice.batches[0]?.entries).toHaveLength(1);

    const later = addWake(addWake(twice, "b2", lint, 3), "b2", testCheck, 3);
    const half = settleWake(later, testCheck, passed());
    expect(readyBatches(half)).toEqual([]);

    const done = settleWake(half, lint, passed());
    expect(readyBatches(done).map((b) => b.id)).toEqual(["b1", "b2"]);
  });

  test("delivery keeps a check registered after the batch was read", () => {
    const read = settleWake(addWake(EMPTY_WAKE, "b1", lint, 1), lint, passed());
    const later = addWake(read, "b1", testCheck, 2);
    const left = withoutDelivered(later, readyBatches(read));
    expect(left.batches.map((b) => b.id)).toEqual(["b1"]);
    expect(left.batches[0]?.entries.map((e) => e.command)).toEqual([testCheck.command]);
    expect(withoutDelivered(read, readyBatches(read)).batches).toEqual([]);
  });

  test("a check queued again after its result is a new entry", () => {
    const file = addWake(settleWake(addWake(EMPTY_WAKE, "b1", lint, 1), lint, passed()), "b2", lint, 9);
    expect(file.batches.map((b) => b.id)).toEqual(["b1", "b2"]);
  });

  test("an entry with no live holder for LOST_AFTER_MS is settled as lost", () => {
    const file = addWake(EMPTY_WAKE, "b1", lint, 0);
    const seen = sweepLost(file, () => false, 1_000);
    expect(seen.batches[0]?.entries[0]?.missingSinceMs).toBe(1_000);
    expect(readyBatches(sweepLost(seen, () => false, 1_000 + LOST_AFTER_MS - 1))).toEqual([]);

    const lost = sweepLost(seen, () => false, 1_000 + LOST_AFTER_MS);
    expect(lost.batches[0]?.entries[0]?.result?.outcome).toBe(WakeOutcome.Lost);
  });

  test("a live holder clears the missing mark", () => {
    const seen = sweepLost(addWake(EMPTY_WAKE, "b1", lint, 0), () => false, 1_000);
    expect(sweepLost(seen, () => true, 2_000).batches[0]?.entries[0]?.missingSinceMs).toBeUndefined();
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

describe("what the agent is told", () => {
  const done = settleWake(settleWake(addWake(addWake(EMPTY_WAKE, "b1", lint, 1), "b1", testCheck, 1), lint, passed()), testCheck, failed("expected 1 got 2"));

  test("the prompt is one marked line that counts passes and names what did not pass", () => {
    const prompt = wakePrompt(readyBatches(done), "/tmp/r.txt");
    expect(prompt.startsWith(WATCH_MARKER)).toBe(true);
    expect(prompt).not.toContain("\n");
    expect(prompt).toContain("1/2 passed");
    expect(prompt).toContain("failed (exit 1) `nx run a:test --changed origin/main`");
    expect(prompt).toContain("/tmp/r.txt");
  });

  test("an all-pass prompt says to carry on", () => {
    const ok = settleWake(addWake(EMPTY_WAKE, "b1", lint, 1), lint, passed());
    expect(wakePrompt(readyBatches(ok), "/tmp/r.txt")).toContain("1/1 passed. Every result is in /tmp/r.txt");
  });

  test("the report holds each command and a failure's output", () => {
    const report = wakeReport(readyBatches(done));
    expect(report).toContain("passed: overbridge check app -- nx run a:lint");
    expect(report).toContain("expected 1 got 2");
  });

  test("a check that never ran says to run it again", () => {
    const notRun = settleWake(addWake(EMPTY_WAKE, "b1", lint, 1), lint, { exit: CheckExit.GaveUp, outcome: WakeOutcome.NotRun, tail: "", endedAtMs: 2 });
    expect(wakeReport(readyBatches(notRun))).toContain("it never ran");
  });
});

describe("wakeStep", () => {
  const base: WakeFacts = { ready: false, pending: true, iceboxedForChecks: false, iceboxedOtherwise: false, ordinary: true, focused: false, agentBusy: false, restingMs: 0, iceboxAfterMinutes: 10 };

  test("delivers a ready batch to an agent at rest", () => {
    expect(wakeStep({ ...base, ready: true })).toBe(WakeStep.Deliver);
  });

  test("holds a ready batch while the agent is busy or iceboxed for another reason", () => {
    expect(wakeStep({ ...base, ready: true, agentBusy: true })).toBe(WakeStep.Wait);
    expect(wakeStep({ ...base, ready: true, iceboxedOtherwise: true })).toBe(WakeStep.Wait);
  });

  test("thaws a workspace iceboxed for its checks", () => {
    expect(wakeStep({ ...base, ready: true, iceboxedForChecks: true })).toBe(WakeStep.Thaw);
  });

  test("iceboxes an ordinary workspace whose agent rested past the limit with only pending checks", () => {
    expect(wakeStep({ ...base, restingMs: 10 * 60_000 })).toBe(WakeStep.Icebox);
    expect(wakeStep({ ...base, restingMs: 10 * 60_000 - 1 })).toBe(WakeStep.Wait);
  });

  test("never iceboxes a focused, busy, special or already iceboxed workspace, or with the limit off", () => {
    const idle = { ...base, restingMs: 60 * 60_000 };
    expect(wakeStep({ ...idle, focused: true })).toBe(WakeStep.Wait);
    expect(wakeStep({ ...idle, restingMs: undefined })).toBe(WakeStep.Wait);
    expect(wakeStep({ ...idle, ordinary: false })).toBe(WakeStep.Wait);
    expect(wakeStep({ ...idle, iceboxedForChecks: true })).toBe(WakeStep.Wait);
    expect(wakeStep({ ...idle, iceboxAfterMinutes: 0 })).toBe(WakeStep.Wait);
    expect(wakeStep({ ...idle, pending: false })).toBe(WakeStep.Wait);
  });
});

describe("a result after the sweep called the run lost", () => {
  const check: WakeCheck = { repo: "app", command: "nx run a:lint", stamp: "t1", passDir: "" };

  test("replaces the lost result, and a second real result changes nothing", () => {
    const lost = sweepLost(sweepLost(addWake(EMPTY_WAKE, "b1", check, 0), () => false, 0), () => false, LOST_AFTER_MS);
    const first = settleWake(lost, check, { exit: 0, outcome: WakeOutcome.Passed, tail: "", endedAtMs: LOST_AFTER_MS + 5 });
    const second = settleWake(first, check, { exit: 1, outcome: WakeOutcome.Failed, tail: "x", endedAtMs: LOST_AFTER_MS + 9 });

    expect(lost.batches[0]?.entries[0]?.result?.outcome).toBe(WakeOutcome.Lost);
    expect(first.batches[0]?.entries[0]?.result?.outcome).toBe(WakeOutcome.Passed);
    expect(second).toEqual(first);
  });
});
