import { describe, expect, test } from "bun:test";
import { createFinisher, Finish, FINISH_RECHECK_MS, type FinishFacts, finishOf } from "../src/finish";

const facts = (over: Partial<FinishFacts> = {}): FinishFacts => ({ clean: true, prsOpen: false, merged: false, ahead: false, ...over });

describe("finishOf", () => {
  test("finished: everything pushed and the PR open or merged, or no commits to raise one for", () => {
    expect(finishOf(facts({ prsOpen: true, ahead: true }))).toBe(Finish.Finished);
    expect(finishOf(facts({ merged: true }))).toBe(Finish.Finished);
    expect(finishOf(facts())).toBe(Finish.Finished);
  });

  test("stalled: unsaved work, or commits with no PR", () => {
    expect(finishOf(facts({ clean: false, prsOpen: true }))).toBe(Finish.Stalled);
    expect(finishOf(facts({ ahead: true }))).toBe(Finish.Stalled);
  });

  test("stalled: proposals still wait on the user, even with the PR open", () => {
    expect(finishOf(facts({ prsOpen: true, openProposals: 2 }))).toBe(Finish.Stalled);
    expect(finishOf(facts({ prsOpen: true, openProposals: 0 }))).toBe(Finish.Finished);
  });
});

describe("createFinisher", () => {
  test("memoises each workspace's verdict and forgets ones no longer stopped", () => {
    let now = 0;
    const calls: string[] = [];
    const finish = createFinisher({ facts: (ws) => (calls.push(ws), facts({ ahead: ws === "b" })), now: () => now });
    expect([...finish(["a", "b"])]).toEqual([["a", Finish.Finished], ["b", Finish.Stalled]]);
    finish(["a"]);
    expect(calls).toEqual(["a", "b"]);
    now = FINISH_RECHECK_MS;
    finish(["a", "b"]);
    expect(calls).toEqual(["a", "b", "a", "b"]);
  });

  test("a workspace git cannot read gets no verdict, and the failure is not retried until the recheck", () => {
    let calls = 0;
    const finish = createFinisher({ facts: () => { calls += 1; throw new Error("git broke"); }, now: () => 0 });
    expect(finish(["a"]).size).toBe(0);
    finish(["a"]);
    expect(calls).toBe(1);
  });
});
