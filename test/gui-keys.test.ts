import { describe, expect, test } from "bun:test";

import { createKeyBatcher, keysForChange } from "../src/gui-keys";

describe("keysForChange", () => {
  const CASES: [string, string, string[]][] = [
    ["", "state.json", ["sidebar", "review"]],
    ["", "server.pid", []],
    ["agent", "ws1.json", ["agent:ws1", "sidebar"]],
    ["agent", "ws1.turn.json", ["agent:ws1", "sidebar"]],
    ["agent", "ws1.tooling", []],
    ["agent", "ws1.launcher.json", []],
    ["agent", "ws1.relaunch.json", []],
    ["agent", "ws1.json.tmp", []],
    ["agent", ".json", []],
    ["requests", "abc.json", ["requests"]],
    ["requests", "abc.json.tmp", []],
    ["turn", "ws1.ring.json", ["turns:ws1"]],
    ["turn", "ws1.json", []],
    ["turn", "ws1.ring.json.tmp", []],
    ["other", "state.json", []],
  ];

  test.each(CASES)("%s/%s", (dir, file, keys) => {
    expect(keysForChange(dir, file)).toEqual(keys);
  });
});

describe("createKeyBatcher", () => {
  function fake() {
    const published: string[] = [];
    const timers = new Map<number, () => void>();
    let next = 1;

    const b = createKeyBatcher({
      publish: (k) => void published.push(k),
      set: (fn) => {
        timers.set(next, fn);

        return next++;
      },
      clear: (h) => void timers.delete(h),
    });

    return { b, published, timers, fire: () => [...timers.values()].forEach((f) => f()) };
  }

  test("a burst publishes each key once, after one timer", () => {
    const { b, published, timers, fire } = fake();

    b.add(["sidebar", "review"]);
    b.add(["sidebar", "agent:ws1"]);
    expect(timers.size).toBe(1);
    expect(published).toEqual([]);

    fire();
    expect(published).toEqual(["sidebar", "review", "agent:ws1"]);
  });

  test("a later change starts a new batch", () => {
    const { b, published, timers, fire } = fake();

    b.add(["sidebar"]);
    fire();
    timers.clear();
    b.add(["sidebar"]);
    expect(timers.size).toBe(1);
    fire();
    expect(published).toEqual(["sidebar", "sidebar"]);
  });

  test("stop drops what is held", () => {
    const { b, published, timers } = fake();

    b.add(["sidebar"]);
    b.stop();
    expect(timers.size).toBe(0);
    expect(published).toEqual([]);
  });
});
