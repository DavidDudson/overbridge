import { describe, expect, test } from "bun:test";
import { checkEnv } from "../src/check-queue";

describe("checkEnv", () => {
  test("caps every tool at the thread count and shares one nx cache per repo", () => {
    const env = checkEnv({ threads: 3 }, "pioneer", "/meta");

    expect(env.NX_PARALLEL).toBe("3");
    expect(env.GOMAXPROCS).toBe("3");
    expect(env.NG_BUILD_MAX_WORKERS).toBe("3");
    expect(env.NX_DAEMON).toBe("false");
    expect(env.NX_CACHE_DIRECTORY).toBe("/meta/nx-cache/pioneer");
  });
});
