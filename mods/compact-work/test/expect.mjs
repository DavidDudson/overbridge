// The few bun:test matchers these specs use, over node:test and node:assert, so `node --test mods/compact-work/test` needs nothing installed.
import assert from "node:assert/strict";
import nodeTest, { describe } from "node:test";

export { describe };

const label = (name, row) => {
  let i = 0;
  const args = Array.isArray(row) ? row : [row];

  return name.replace(/%[sp]/g, () => {
    const v = args[i++];

    return typeof v === "string" ? v : JSON.stringify(v);
  });
};

export const test = (name, fn) => nodeTest(name, fn);
test.each = (table) => (name, fn) => {
  for (const row of table) nodeTest(label(name, row), () => fn(...(Array.isArray(row) ? row : [row])));
};
export const it = test;

const matchers = (actual, neg) => ({
  toBe: (want) => (neg ? assert.notStrictEqual(actual, want) : assert.strictEqual(actual, want)),
  toEqual: (want) => (neg ? assert.notDeepEqual(actual, want) : assert.deepEqual(actual, want)),
  toContain: (want) => assert.ok(actual.includes(want) !== neg, `${JSON.stringify(actual)} ${neg ? "contains" : "lacks"} ${JSON.stringify(want)}`),
  toBeDefined: () => assert.ok((actual !== undefined) !== neg),
  toBeUndefined: () => assert.ok((actual === undefined) !== neg),
  toMatchObject: (want) => (neg ? assert.throws(() => assert.partialDeepStrictEqual(actual, want)) : assert.partialDeepStrictEqual(actual, want)),
});

export const expect = (actual) => ({ ...matchers(actual, false), not: matchers(actual, true) });
