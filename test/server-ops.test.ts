import { describe, expect, test } from "bun:test";
import { isRateLimited } from "../src/rate-limit";

describe("rate limit gate", () => {
  test("recognises what gh and GraphQL print for a limit", () => {
    for (const t of ["gh: API rate limit exceeded for user ID 1 (HTTP 403)", "You have exceeded a secondary rate limit", `{"errors":[{"type":"RATE_LIMITED"}]}`]) expect(isRateLimited(t)).toBe(true);

    for (const t of ["could not resolve to a PullRequest", "rateLimit{cost remaining}", "timed out"]) expect(isRateLimited(t)).toBe(false);
  });
});
