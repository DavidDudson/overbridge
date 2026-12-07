import { describe, expect, test } from "bun:test";
import { checkEnv } from "../src/check-queue";

const who = { repo: "pioneer", ws: "ws1", review: false };
const caps = (threads: number) => ({ threads, heavyThreads: 0, heavyMemoryMb: 0 });

describe("checkEnv", () => {
  test("caps every tool at the thread count and shares one nx cache per repo", () => {
    expect(checkEnv(caps(3), who, "/meta", {})).toEqual({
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
    expect(checkEnv(caps(2), { ...who, review: true, ws: "review-pioneer-4" }, "/meta", {}).NX_CACHE_DIRECTORY).toBe("/meta/nx-cache/pioneer/review-pioneer-4");
    expect(checkEnv(caps(2), who, "/meta", { NX_CACHE_DIRECTORY: "/mine" })).not.toHaveProperty("NX_CACHE_DIRECTORY");
  });

  test("threads 0 adds nothing", () => {
    expect(checkEnv(caps(0), who, "/meta", {})).toEqual({});
  });

  test("a heavy run gets heavy-threads in place of threads, and a node heap cap that keeps the caller's other options", () => {
    const heavy = { threads: 4, heavyThreads: 1, heavyMemoryMb: 3072 };
    const env = checkEnv(heavy, { ...who, heavy: true }, "/meta", { NODE_OPTIONS: "--trace-warnings" });
    expect(env.NX_PARALLEL).toBe("1");
    expect(env.NG_BUILD_MAX_WORKERS).toBe("1");
    expect(env.NODE_OPTIONS).toBe("--trace-warnings --max-old-space-size=3072");
    expect(checkEnv(heavy, who, "/meta", {}).NX_PARALLEL).toBe("4");
    expect(checkEnv(heavy, who, "/meta", {})).not.toHaveProperty("NODE_OPTIONS");
  });

  test("an exported heap size wins, 0 turns the heap cap off, and heavy-threads 0 falls back to threads", () => {
    expect(checkEnv({ threads: 2, heavyThreads: 1, heavyMemoryMb: 3072 }, { ...who, heavy: true }, "/meta", { NODE_OPTIONS: "--max-old-space-size=9000" })).not.toHaveProperty("NODE_OPTIONS");
    expect(checkEnv({ threads: 2, heavyThreads: 1, heavyMemoryMb: 0 }, { ...who, heavy: true }, "/meta", {})).not.toHaveProperty("NODE_OPTIONS");
    expect(checkEnv({ threads: 2, heavyThreads: 0, heavyMemoryMb: 0 }, { ...who, heavy: true }, "/meta", {}).NX_PARALLEL).toBe("2");
  });

  test("threads 0 still caps a heavy run's heap", () => {
    expect(checkEnv({ threads: 0, heavyThreads: 0, heavyMemoryMb: 2048 }, { ...who, heavy: true }, "/meta", {})).toEqual({ NODE_OPTIONS: "--max-old-space-size=2048" });
  });
});
