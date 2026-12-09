import { describe, expect, test } from "bun:test";
import { suggestedRule, timeoutFor, TimeoutSource, type TimeoutSettings } from "../src/check-timeout";

const base: TimeoutSettings = { timeoutSeconds: 120, heavyTimeoutSeconds: 360, timeoutRules: [], timeoutHeadroom: 2, maxTimeoutSeconds: 480 };

describe("timeoutFor", () => {
  test("a light command with no history gets the plain limit", () => {
    expect(timeoutFor(base, "eslint src", false)).toEqual({ seconds: 120, source: TimeoutSource.Default });
  });

  test("a heavy command gets the heavy limit, never a shorter one", () => {
    expect(timeoutFor(base, "nx run portal:build", true)).toEqual({ seconds: 360, source: TimeoutSource.Heavy });
    expect(timeoutFor({ ...base, timeoutSeconds: 600 }, "tsc", true).seconds).toBe(600);
  });

  test("the first matching rule wins and is not capped", () => {
    const s = { ...base, timeoutRules: [{ match: "portal:build", seconds: 900 }, { match: "build", seconds: 60 }] };

    expect(timeoutFor(s, "nx run portal:build", true)).toEqual({ seconds: 900, source: TimeoutSource.Rule });
    expect(timeoutFor(s, "nx run web:build", true).seconds).toBe(60);
  });

  test("a command that passed in 200 s gets headroom, up to the cap", () => {
    expect(timeoutFor(base, "tsc -b", true, { runMs: 200_000 })).toEqual({ seconds: 400, source: TimeoutSource.Adaptive });
    expect(timeoutFor(base, "tsc -b", true, { runMs: 400_000 }).seconds).toBe(480);
  });

  test("headroom never lowers a limit and 0 turns it off", () => {
    expect(timeoutFor(base, "vitest run a.spec.ts", false, { runMs: 5_000 }).seconds).toBe(120);
    expect(timeoutFor({ ...base, timeoutHeadroom: 0 }, "tsc", false, { runMs: 200_000 }).seconds).toBe(120);
  });
});

describe("suggestedRule", () => {
  test("rounds 1.5x the slowest run up to 30 s", () => {
    expect(suggestedRule("tsc -b", 200)).toContain("seconds: 300");
    expect(suggestedRule("tsc -b", 121)).toContain("seconds: 210");
  });
});
