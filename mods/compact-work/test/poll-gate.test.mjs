import { describe, expect, test } from "./expect.mjs";
import { AGENT_WAIT_MS, createPollGate, POLL_BUDGET_MS, PollCost, pollPlanOf } from "../hooks/poll-gate.mjs";

const bash = (command) => pollPlanOf("Bash", { command });
const repl = (code) => pollPlanOf("REPL", { code });
const POLL = pollPlanOf("Poll", {});

describe("pollPlanOf", () => {
  test("Poll counts its whole wait", () => {
    expect(POLL).toEqual({ cost: PollCost.Poll, plannedMs: 0 });
  });

  test.each([
    ["sleep 5", 5_000],
    ["sleep 30s", 30_000],
    ["sleep 1.5", 1_500],
    ["sleep 2m", 120_000],
    ["sleep 2h", 7_200_000],
    ["sleep 1d", 86_400_000],
    ["sleep 1m 30s", 90_000],
    ["sleep 5 && tail out; sleep 10", 15_000],
  ])("a shell %p counts the sleeps it names", (command, plannedMs) => {
    expect(bash(command)).toEqual({ cost: PollCost.Sleeps, plannedMs });
  });

  test("a shell loop that sleeps counts its whole run", () => {
    expect(bash("while ! test -f done; do sleep 5; done")).toEqual({ cost: PollCost.Elapsed, plannedMs: 5_000 });
  });

  test.each([
    "rg 'sleep 90' src",
    'git commit -m "sleep 120 then retry"',
    "rg sleepy src",
    "echo done | grep -v sleep",
  ])("a shell %p that only mentions sleep does not poll", (command) => {
    expect(bash(command).cost).toBe(PollCost.None);
  });

  test("a script sleep with a literal counts that sleep", () => {
    expect(repl("await sleep(90_000)")).toEqual({ cost: PollCost.Sleeps, plannedMs: 90_000 });
  });

  test("a script that sleeps an unknown time, loops on a sleep or sets an interval counts its whole run", () => {
    expect(repl("await sleep(delayMs)").cost).toBe(PollCost.Elapsed);
    expect(repl("for (;;) { if (await done()) break; await sleep(500) }")).toEqual({ cost: PollCost.Elapsed, plannedMs: 500 });
    expect(repl("setInterval(check, 1000)").cost).toBe(PollCost.Elapsed);
  });

  test("a script that only holds sleep in a string, or runs no sleep, does not poll", () => {
    expect(repl("await edit(f, 'a', 'await sleep(90_000)')").cost).toBe(PollCost.None);
    expect(repl("await $`ls`").cost).toBe(PollCost.None);
    expect(repl("for (const f of files) log(f)").cost).toBe(PollCost.None);
  });

  test("other tools do not poll", () => {
    expect(pollPlanOf("Read", { file_path: "/a" }).cost).toBe(PollCost.None);
  });
});

describe("createPollGate", () => {
  test("lets polling run up to the budget and refuses past it", () => {
    const gate = createPollGate();
    gate.ran(POLL, 0, POLL_BUDGET_MS);
    expect(gate.denialFor(POLL)).toBeUndefined();
    gate.ran(POLL, POLL_BUDGET_MS, POLL_BUDGET_MS + 1);
    const denial = gate.denialFor(POLL);
    expect(denial).toContain("polled for 60s already");
    expect(denial).toContain("AskUserQuestion");
  });

  test("refuses one call whose sleeps exceed what is left", () => {
    const gate = createPollGate();
    expect(gate.denialFor(bash("sleep 60"))).toBeUndefined();
    expect(gate.denialFor(bash("sleep 61"))).toContain("would wait 61s more");
    gate.ran(POLL, 0, 50_000);
    expect(gate.denialFor(repl("await sleep(20000)"))).toBeDefined();
    expect(gate.denialFor(repl("await sleep(5000)"))).toBeUndefined();
  });

  test("never refuses a call that does not poll", () => {
    const gate = createPollGate();
    gate.ran(POLL, 0, 10 * POLL_BUDGET_MS);
    expect(gate.denialFor(pollPlanOf("Read", {}))).toBeUndefined();
  });

  const spent = () => {
    const gate = createPollGate();
    gate.ran(POLL, 0, 2 * POLL_BUDGET_MS);
    return gate;
  };

  test.each(["Agent", "mcp__overbridge__review_coderabbit", "mcp__overbridge__propose_review"])("a Poll is free while a %p call is in flight", (tool) => {
    const gate = spent();
    gate.callStarted(tool, "c1");
    expect(gate.denialFor(POLL, 0)).toBeUndefined();
    gate.callEnded("c1", {}, 0);
    expect(gate.denialFor(POLL, 0)).toBeDefined();
  });

  test("a Poll is free until a launched background agent ends", () => {
    const gate = spent();
    gate.callStarted("Agent", "c1");
    gate.callEnded("c1", { status: "async_launched", agentId: "a1" }, 0);
    gate.reset();
    gate.ran(POLL, 0, 2 * POLL_BUDGET_MS);
    expect(gate.denialFor(POLL, 0)).toBeUndefined();
    gate.agentEnded("a1");
    expect(gate.denialFor(POLL, 0)).toBeDefined();
  });

  test("a background agent whose end is never seen stops freeing Polls", () => {
    const gate = spent();
    gate.callStarted("Agent", "c1");
    gate.callEnded("c1", { status: "async_launched", agentId: "a1" }, 1_000);
    expect(gate.denialFor(POLL, 1_000 + AGENT_WAIT_MS - 1)).toBeUndefined();
    expect(gate.denialFor(POLL, 1_000 + AGENT_WAIT_MS)).toBeDefined();
  });

  test("a pending agent leaves sleeps and poll loops gated", () => {
    const gate = spent();
    gate.callStarted("Agent", "c1");
    expect(gate.denialFor(bash("sleep 61"))).toBeDefined();
    expect(gate.denialFor(repl("while (!done) await sleep(500)"))).toBeDefined();
  });

  test("counts only the named sleeps of a command that also does work", () => {
    const gate = createPollGate();
    gate.ran(bash("sleep 2 && just test"), 0, 180_000);
    expect(gate.waitedMs()).toBe(2_000);
  });

  test("counts overlapping polls once", () => {
    const gate = createPollGate();
    gate.ran(POLL, 0, 40_000);
    gate.ran(POLL, 10_000, 40_000);
    gate.ran(POLL, 30_000, 50_000);
    expect(gate.waitedMs()).toBe(50_000);
  });

  test("a question about something else does not lift the limit", () => {
    const gate = createPollGate();
    gate.ran(POLL, 0, 2 * POLL_BUDGET_MS);
    gate.answered({ questions: [{ question: "Which approach, A or B?" }] });
    expect(gate.denialFor(POLL)).toBeDefined();
  });

  test("any question answered after a refusal lifts the limit", () => {
    const gate = createPollGate();
    gate.ran(POLL, 0, 2 * POLL_BUDGET_MS);
    expect(gate.denialFor(POLL)).toBeDefined();
    gate.answered({ questions: [{ question: "Keep going?" }] });
    expect(gate.denialFor(POLL)).toBeUndefined();
  });

  test("a question about waiting lifts the limit before any refusal", () => {
    const gate = createPollGate();
    gate.answered({ questions: [{ question: "Can I wait up to 10 minutes for CI?" }] });
    gate.ran(POLL, 0, 10 * POLL_BUDGET_MS);
    expect(gate.denialFor(POLL)).toBeUndefined();
  });

  test("a user prompt clears the time spent and the grant", () => {
    const gate = createPollGate();
    gate.answered({ questions: [{ question: "Can I keep polling?" }] });
    gate.ran(POLL, 0, 2 * POLL_BUDGET_MS);
    gate.reset();
    expect(gate.waitedMs()).toBe(0);
    gate.ran(POLL, 0, 2 * POLL_BUDGET_MS);
    expect(gate.denialFor(POLL)).toBeDefined();
  });
});
