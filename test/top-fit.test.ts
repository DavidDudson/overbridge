import { describe, expect, test } from "bun:test";
import { PaneResize } from "../src/mux";
import { afterStep, MAX_FIT_STEPS, maxTopRows, planFit, settle } from "../src/top-fit";

describe("planFit", () => {
  test("grows a short pane, and shrinks only while a known step leaves it tall enough", () => {
    expect(planFit(5, 8, {})).toBe(PaneResize.Grow);
    expect(planFit(11, 8, { stepRows: 3 })).toBe(PaneResize.Shrink);
    expect(planFit(10, 8, { stepRows: 3 })).toBeUndefined();
    expect(planFit(8, 8, { stepRows: 3 })).toBeUndefined();
  });

  test("with no step size known, a tall pane shrinks once to learn it, and an overshoot grows back and settles", () => {
    expect(planFit(9, 6, {})).toBe(PaneResize.Shrink);
    const learnt = afterStep({}, 9, 5, 6);
    expect(planFit(5, 6, learnt)).toBe(PaneResize.Grow);
    expect(planFit(9, 6, afterStep(learnt, 5, 9, 6))).toBeUndefined();
  });

  test("leaves a settled height alone, so a resize by hand stays, until the needed height changes", () => {
    const state = settle({ stepRows: 3 }, 8);
    expect(planFit(20, 8, state)).toBeUndefined();
    expect(planFit(5, 8, state)).toBeUndefined();
    expect(planFit(5, 9, state)).toBe(PaneResize.Grow);
  });

  test("a stuck height is forgotten once the pane moves or the needed height changes", () => {
    const stuck = afterStep({}, 5, 5, 8);
    expect(afterStep(stuck, 5, 6, 6).stuckRows).toBeUndefined();
    expect(settle(stuck, 7).stuckRows).toBeUndefined();
    expect(settle(stuck, 8).stuckRows).toBe(8);
    expect(planFit(6, 8, settle(stuck, 7))).toBe(PaneResize.Grow);
  });

  test("a step that changed nothing stops further steps at that height", () => {
    const stuck = afterStep({}, 5, 5, 8);
    expect(stuck.stuckRows).toBe(8);
    expect(planFit(5, 8, stuck)).toBeUndefined();
    expect(planFit(5, 9, stuck)).toBe(PaneResize.Grow);
    expect(afterStep({}, 5, 8, 8)).toMatchObject({ stepRows: 3 });
    expect(afterStep({}, 8, 5, 5)).toMatchObject({ stepRows: 3 });
  });

  test("steps toward one height are bounded, and the budget restarts when the needed height changes", () => {
    let state = {};
    let rows = 5;
    let taken = 0;

    while (planFit(rows, 40, state) === PaneResize.Grow) {
      state = afterStep(state, rows, rows + 1, 40);
      rows++;
      taken++;
    }

    expect(taken).toBe(MAX_FIT_STEPS);
    expect(planFit(rows, 41, state)).toBe(PaneResize.Grow);
  });

  test("the top pane may take a third of its window at most", () => {
    expect(maxTopRows(68)).toBe(22);
    expect(maxTopRows(24)).toBe(8);
    expect(maxTopRows(1)).toBe(1);
  });
});
