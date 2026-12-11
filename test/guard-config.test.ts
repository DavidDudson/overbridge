import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cacheKey, guardConfigFile, guardLayersOf, readCache, writeCache, type GuardLayers } from "../src/guard-config";
import { rootConfigPath } from "../src/project-config";

const layers: GuardLayers = {
  guard: { readPaths: ["~/notes"], readRootConfig: false, deny: [{ pattern: /rm\s+-rf/i, reason: "no" }], requireCheck: ["nx"], requireCheckScripts: ["test"] },
  ghBulk: { nudge: false, windowSeconds: 30 },
  checkWake: { enabled: false },
  nativeTools: { mode: "nudge", allow: ["status"] },
  watch: { localReview: false },
};

describe("guard config cache", () => {
  let dir: string;
  let file: string;
  let cache: string;

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "guard-config-"));
    file = join(dir, "config.yml");
    cache = join(dir, "guard-config.json");
    writeFileSync(file, "guard:\n  deny: []\n");
  });

  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  test("keeps the guard's layers, regexes included, across a write and a read", () => {
    const key = cacheKey(file, "v1.2.3");
    writeCache(cache, key, layers);

    expect(readCache(cache, key)).toEqual(layers);
    expect(readCache(cache, key)?.guard.deny[0]!.pattern.test("RM -rf /")).toBe(true);
  });

  test("a changed config.yml, a new version or a missing cache is a miss", () => {
    const key = cacheKey(file, "v1.2.3");
    writeCache(cache, key, layers);
    writeFileSync(file, "guard:\n  deny: []\n# edited\n");

    expect(readCache(cache, cacheKey(file, "v1.2.3"))).toBeUndefined();
    expect(readCache(cache, cacheKey(file, "v1.2.4"))).toBeUndefined();
    expect(readCache(join(dir, "none.json"), key)).toBeUndefined();
  });

  test("a dev checkout is never cached", () => {
    expect(cacheKey(file, "dev")).toBeUndefined();
    writeCache(cache, undefined, layers);

    expect(existsSync(cache)).toBe(false);
  });

  test("a garbled cache is a miss, not an error", () => {
    writeFileSync(cache, "{not json");

    expect(readCache(cache, cacheKey(file, "v1.2.3"))).toBeUndefined();
  });

  test("a miss parses config.yml and fills the cache; the next call reads the cache", async () => {
    const saved = process.env.OVERBRIDGE_VERSION;
    process.env.OVERBRIDGE_VERSION = "v9.9.9";

    try {
      writeFileSync(file, "guard:\n  read-paths: [~/notes]\n");
      const first = (await guardLayersOf(file, cache))();
      expect(first.guard.readPaths).toEqual(["~/notes"]);
      expect(existsSync(cache)).toBe(true);

      // the cached copy is what a hit returns, so a doctored cache shows the file was not parsed again
      const key = cacheKey(file);
      writeCache(cache, key, { ...first, guard: { ...first.guard, readPaths: ["from-cache"] } });
      expect((await guardLayersOf(file, cache))().guard.readPaths).toEqual(["from-cache"]);
    } finally {
      if (saved === undefined) delete process.env.OVERBRIDGE_VERSION;
      else process.env.OVERBRIDGE_VERSION = saved;
    }
  });

  test("an invalid config.yml throws when the layers are read and is never cached", async () => {
    const saved = process.env.OVERBRIDGE_VERSION;
    process.env.OVERBRIDGE_VERSION = "v9.9.9";

    try {
      writeFileSync(file, "bogus-key: 1\n");
      const layersOf = await guardLayersOf(file, cache);

      expect(() => layersOf()).toThrow("bogus-key");
      expect(existsSync(cache)).toBe(false);
    } finally {
      if (saved === undefined) delete process.env.OVERBRIDGE_VERSION;
      else process.env.OVERBRIDGE_VERSION = saved;
    }
  });

  test("names the same file as the root config", () => {
    expect(guardConfigFile()).toBe(rootConfigPath());
  });
});
