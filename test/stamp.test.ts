import { describe, expect, test } from "bun:test";
import { isDue, isOlder, isYoung } from "../src/stamp";

const NOW = 1_000_000_000_000;
const HOUR = 3_600_000;

describe("isDue", () => {
  test("never stamped, or an interval ago, is due", () => {
    expect(isDue(undefined, NOW, 60_000)).toBe(true);
    expect(isDue(NOW - 60_000, NOW, 60_000)).toBe(true);
    expect(isDue(NOW - 59_999, NOW, 60_000)).toBe(false);
  });

  test("a stamp up to one interval ahead waits; further ahead is expired", () => {
    expect(isDue(NOW + 60_000, NOW, 60_000)).toBe(false);
    expect(isDue(NOW + 60_001, NOW, 60_000)).toBe(true);
    expect(isDue(NOW + 9 * HOUR, NOW, 60_000)).toBe(true);
    expect(isDue(Number.NaN, NOW, 60_000)).toBe(true);
  });
});

describe("isOlder", () => {
  test("past the age either side of now, not at it", () => {
    expect(isOlder(NOW - 60_000, NOW, 60_000)).toBe(false);
    expect(isOlder(NOW - 60_001, NOW, 60_000)).toBe(true);
    expect(isOlder(NOW + 60_000, NOW, 60_000)).toBe(false);
    expect(isOlder(NOW + 60_001, NOW, 60_000)).toBe(true);
  });
});

describe("isYoung", () => {
  test("young only while within the age; future and unstamped are not", () => {
    expect(isYoung(NOW - 10, NOW, 60_000)).toBe(true);
    expect(isYoung(NOW - 60_000, NOW, 60_000)).toBe(false);
    expect(isYoung(NOW + 9 * HOUR, NOW, 60_000)).toBe(false);
    expect(isYoung(undefined, NOW, 60_000)).toBe(false);
  });
});
