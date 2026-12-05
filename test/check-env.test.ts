import { describe, expect, test } from "bun:test";
import { checkEnv } from "../src/check-queue";

const who = { repo: "pioneer", ws: "ws1", review: false };

describe("checkEnv", () => {
  test("caps every tool at the thread count and shares one nx cache per repo", () => {
    expect(checkEnv({ threads: 3 }, who, "/meta", {})).toEqual({
      NX_DAEMON: "false",
      NX_PARALLEL: "3",
      NX_CACHE_DIRECTORY: "/meta/nx-cache/pioneer",
      NG_BUILD_MAX_WORKERS: "3",
      GOMAXPROCS: "3",
      UV_THREADPOOL_SIZE: "3",
      VITEST_MAX_WORKERS: "3",
    });
  });

  test("a review workspace gets its own cache, and an exported cache directory wins", () => {
    expect(checkEnv({ threads: 2 }, { ...who, review: true, ws: "review-pioneer-4" }, "/meta", {}).NX_CACHE_DIRECTORY).toBe("/meta/nx-cache/pioneer/review-pioneer-4");
    expect(checkEnv({ threads: 2 }, who, "/meta", { NX_CACHE_DIRECTORY: "/mine" })).not.toHaveProperty("NX_CACHE_DIRECTORY");
  });

  test("threads 0 adds nothing", () => {
    expect(checkEnv({ threads: 0 }, who, "/meta", {})).toEqual({});
  });
});
