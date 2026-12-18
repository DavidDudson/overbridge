import { describe, expect, test } from "bun:test";
import { FETCH_REUSE_MS, fetchOnce } from "../src/git";

describe("fetchOnce", () => {
  test("a start fetches a repo once, and again after the reuse window", () => {
    let fetches = 0;
    let t = 1000;
    const spec = { name: "fetch-once-repo", url: "x" };
    const doFetch = () => void fetches++;
    fetchOnce(spec, () => t, doFetch);
    fetchOnce(spec, () => t + 5, doFetch);
    fetchOnce(spec, () => t + FETCH_REUSE_MS - 1, doFetch);
    expect(fetches).toBe(1);
    t += FETCH_REUSE_MS;
    fetchOnce(spec, () => t, doFetch);
    expect(fetches).toBe(2);
  });

  test("each repo has its own window", () => {
    let fetches = 0;
    const doFetch = () => void fetches++;
    fetchOnce({ name: "fetch-once-a", url: "x" }, () => 0, doFetch);
    fetchOnce({ name: "fetch-once-b", url: "x" }, () => 0, doFetch);
    expect(fetches).toBe(2);
  });
});
