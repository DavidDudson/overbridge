import { describe, expect, test } from "bun:test";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { KEPT_PASSES, passedOn, passesFile, readPasses, recordPass, withPass } from "../src/check-pass";

describe("check passes", () => {
  test("a pass matches only the same repo, command and tree", () => {
    const store = withPass({}, "app", "just test", "t1", 1);
    expect(passedOn(store, "app", "just test", "t1")).toBe(true);
    expect(passedOn(store, "app", "just test", "t2")).toBe(false);
    expect(passedOn(store, "app", "just lint", "t1")).toBe(false);
    expect(passedOn(store, "other", "just test", "t1")).toBe(false);
  });

  test("a later pass replaces the earlier tree", () => {
    const store = withPass(withPass({}, "app", "c", "t1", 1), "app", "c", "t2", 2);
    expect(passedOn(store, "app", "c", "t1")).toBe(false);
    expect(passedOn(store, "app", "c", "t2")).toBe(true);
  });

  test("keeps only the newest passes", () => {
    const store = Array.from({ length: KEPT_PASSES + 5 }, (_, i) => i).reduce((s, i) => withPass(s, "app", `c${i}`, "t", i), {});
    expect(Object.keys(store)).toHaveLength(KEPT_PASSES);
    expect(passedOn(store, "app", "c0", "t")).toBe(false);
    expect(passedOn(store, "app", `c${KEPT_PASSES + 4}`, "t")).toBe(true);
  });

  test("round-trips through the file, and a missing or broken file reads as empty", () => {
    const meta = mkdtempSync(join(tmpdir(), "pass-"));
    expect(readPasses(meta)).toEqual({});
    recordPass(meta, "app", "just test", "t1", 5);
    expect(passedOn(readPasses(meta), "app", "just test", "t1")).toBe(true);
    writeFileSync(passesFile(meta), "{not json");
    expect(readPasses(meta)).toEqual({});
    writeFileSync(passesFile(meta), JSON.stringify({ k: { tree: 3 }, j: "x" }));
    expect(readPasses(meta)).toEqual({});
  });
});
