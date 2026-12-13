import { describe, expect, test } from "bun:test";
import { CHECK_LOOP_REASON, CHECK_WAIT_REASON, checkWaitRefusal, LONG_SLEEP_REASON, longestSleep } from "../src/check-wait";

describe("checkWaitRefusal", () => {
  test("refuses a check run in the background", () => {
    expect(checkWaitRefusal("overbridge check app --changed --base origin/main", true)).toBe(CHECK_WAIT_REASON);
    expect(checkWaitRefusal("cd app && overbridge check app -- nx run a:lint", true)).toBe(CHECK_WAIT_REASON);
  });

  test("allows a check in the foreground and other background work", () => {
    expect(checkWaitRefusal("overbridge check app -- nx run a:lint", false)).toBeUndefined();
    expect(checkWaitRefusal("pnpm dev", true)).toBeUndefined();
  });

  test("refuses a sleep before reading a background task's output", () => {
    expect(checkWaitRefusal("sleep 20 && tail -5 /private/tmp/claude-502/x/tasks/b1x2.output", false)).toBe(CHECK_WAIT_REASON);
    expect(checkWaitRefusal("sleep 5; ls ~/workspaces-ob/.overbridge/check-queue", false)).toBe(CHECK_WAIT_REASON);
  });

  test("reads a quoted sleep duration like a bare one", () => {
    expect(checkWaitRefusal("sleep '120'", false)).toBe(LONG_SLEEP_REASON);
    expect(checkWaitRefusal('sleep "120"', false)).toBe(LONG_SLEEP_REASON);
    expect(checkWaitRefusal("sleep '20' && tail -5 /tmp/x/tasks/b1.output", false)).toBe(CHECK_WAIT_REASON);
  });

  test("allows reading a task's output with no sleep", () => {
    expect(checkWaitRefusal("tail -5 /private/tmp/x/tasks/b1x2.output", false)).toBeUndefined();
  });

  test("refuses a sleep loop around a check", () => {
    expect(checkWaitRefusal("until overbridge check app -- nx run a:lint; do sleep 10; done", false)).toBe(CHECK_WAIT_REASON);
  });

  test("refuses a check inside a loop, sleep or not", () => {
    expect(checkWaitRefusal("for r in a b c; do overbridge check $r -- nx run $r:lint; done", false)).toBe(CHECK_LOOP_REASON);
    expect(checkWaitRefusal("until overbridge check app -- nx run a:lint; do :; done", false)).toBe(CHECK_LOOP_REASON);
    expect(checkWaitRefusal("for f in a b; do echo $f; done", false)).toBeUndefined();
  });

  test("refuses a long sleep anywhere in the command", () => {
    expect(checkWaitRefusal("sleep 30", false)).toBe(LONG_SLEEP_REASON);
    expect(checkWaitRefusal("sleep 2m && git status", false)).toBe(LONG_SLEEP_REASON);
    expect(checkWaitRefusal("while true; do sleep 45; done", false)).toBe(LONG_SLEEP_REASON);
  });

  test("allows a short sleep and words that only mention sleep", () => {
    expect(checkWaitRefusal("sleep 2 && curl -s localhost:3000", false)).toBeUndefined();
    expect(checkWaitRefusal("rg sleep src", false)).toBeUndefined();
  });
});

describe("longestSleep", () => {
  test("adds the durations of one sleep and takes the longest", () => {
    expect(longestSleep("sleep 1m 30s")).toBe(90);
    expect(longestSleep("sleep 5; sleep 0.5")).toBe(5);
    expect(longestSleep("echo hi")).toBe(0);
  });
});
