import { describe, expect, test } from "bun:test";
import { duePasses, isPassName, PASS_ORDER, TICK_SLACK_MS } from "../src/pass-schedule";

const every = { usage: 10_000, reclaim: 20_000, reap: 60_000, priority: 20_000 };

describe("duePasses", () => {
  test("every pass is due on the first tick, in run order", () => {
    expect(duePasses(every, {}, 1_000)).toEqual([...PASS_ORDER]);
  });

  test("only the passes whose beat has come are due", () => {
    const last = { usage: 0, reclaim: 0, reap: 0, priority: 0 };

    expect(duePasses(every, last, 10_000)).toEqual(["usage"]);
    expect(duePasses(every, last, 20_000)).toEqual(["usage", "reclaim", "priority"]);
    expect(duePasses(every, last, 60_000)).toEqual([...PASS_ORDER]);
  });

  test("a tick a little early still runs the pass", () => {
    expect(duePasses(every, { usage: 0, reclaim: 0, reap: 0, priority: 0 }, 10_000 - TICK_SLACK_MS)).toEqual(["usage"]);
    expect(duePasses(every, { usage: 0, reclaim: 0, reap: 0, priority: 0 }, 10_000 - TICK_SLACK_MS - 1)).toEqual([]);
  });

  test("usage runs before the passes that read its sample", () => {
    expect(PASS_ORDER.indexOf("usage")).toBeLessThan(PASS_ORDER.indexOf("reclaim"));
  });
});

test("isPassName", () => {
  expect(isPassName("reap")).toBe(true);
  expect(isPassName("usage sample")).toBe(false);
});
