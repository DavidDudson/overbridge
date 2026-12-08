import { describe, expect, test } from "bun:test";
import { afterPoll, emptyGate, granted, POLL_BUDGET_MS, pollDenial, pollPlanOf } from "../mods/compact-work/hooks/poll-gate";

describe("pollPlanOf", () => {
  test("Poll always polls, with no known wait", () => {
    expect(pollPlanOf("Poll", {})).toEqual({ isPolling: true, plannedMs: 0 });
  });

  test("a shell sleep polls and names its longest wait", () => {
    expect(pollPlanOf("Bash", { command: "sleep 5 && tail out; sleep 2m" })).toEqual({ isPolling: true, plannedMs: 120_000 });
    expect(pollPlanOf("Bash", { command: "sleep 1.5" })).toEqual({ isPolling: true, plannedMs: 1500 });
  });

  test("a shell command without sleep does not poll", () => {
    expect(pollPlanOf("Bash", { command: "rg sleepy src" }).isPolling).toBe(false);
  });

  test("a script that sleeps or sets a timer polls", () => {
    expect(pollPlanOf("REPL", { code: "await sleep(90_000)" })).toEqual({ isPolling: true, plannedMs: 90_000 });
    expect(pollPlanOf("REPL", { code: "setInterval(check, 1000)" })).toEqual({ isPolling: true, plannedMs: 0 });
    expect(pollPlanOf("REPL", { code: "await $`ls`" }).isPolling).toBe(false);
  });

  test("other tools do not poll", () => {
    expect(pollPlanOf("Read", { file_path: "/a" }).isPolling).toBe(false);
  });
});

describe("pollDenial", () => {
  const poll = pollPlanOf("Poll", {});

  test("lets polling run inside the budget", () => {
    expect(pollDenial(afterPoll(emptyGate(), POLL_BUDGET_MS), poll)).toBeUndefined();
  });

  test("refuses polling past the budget and says to ask", () => {
    const denial = pollDenial(afterPoll(emptyGate(), POLL_BUDGET_MS + 1), poll);
    expect(denial).toContain("polled for 60s already");
    expect(denial).toContain("AskUserQuestion");
  });

  test("refuses one call that names a sleep longer than the budget", () => {
    expect(pollDenial(emptyGate(), pollPlanOf("Bash", { command: "sleep 90" }))).toContain("would wait 90s more");
  });

  test("counts a planned sleep on top of time already spent", () => {
    const gate = afterPoll(emptyGate(), 50_000);
    expect(pollDenial(gate, pollPlanOf("REPL", { code: "await sleep(20000)" }))).toBeDefined();
    expect(pollDenial(gate, pollPlanOf("REPL", { code: "await sleep(5000)" }))).toBeUndefined();
  });

  test("never refuses a call that does not poll", () => {
    expect(pollDenial(afterPoll(emptyGate(), 10 * POLL_BUDGET_MS), pollPlanOf("Read", {}))).toBeUndefined();
  });

  test("an answered question lifts the limit", () => {
    expect(pollDenial(granted(afterPoll(emptyGate(), 10 * POLL_BUDGET_MS)), poll)).toBeUndefined();
  });
});

describe("afterPoll", () => {
  test("adds the elapsed time and ignores a negative one", () => {
    expect(afterPoll(afterPoll(emptyGate(), 1000), -5).waitedMs).toBe(1000);
  });
});
