import { describe, expect, test } from "bun:test";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFileSync } from "node:child_process";
import { KEPT_PASSES, inputsStamp, passedOn, passesFile, readPasses, recordPass, refStamp, refsIn, resolveRef, shouldRecord, withPass } from "../src/check-pass";

describe("check inputs", () => {
  const files = (m: Record<string, string>) => ({ list: () => Object.keys(m), read: (p: string) => (p in m ? Buffer.from(m[p] ?? "") : undefined) });

  test("same matched content gives the same stamp, whatever else changes", () => {
    const a = inputsStamp(["package.json", "src/**"], files({ "package.json": "1", "src/a.ts": "a", "README.md": "x" }));
    const b = inputsStamp(["package.json", "src/**"], files({ "package.json": "1", "src/a.ts": "a", "README.md": "changed", "new.txt": "n" }));
    expect(a).toStartWith("inputs:");
    expect(b).toBe(a);
  });

  test("a changed, added or removed input changes the stamp", () => {
    const globs = ["src/**"];
    const base = inputsStamp(globs, files({ "src/a.ts": "a" }));
    expect(inputsStamp(globs, files({ "src/a.ts": "b" }))).not.toBe(base);
    expect(inputsStamp(globs, files({ "src/a.ts": "a", "src/b.ts": "" }))).not.toBe(base);
    expect(inputsStamp(globs, files({ "src/a.ts": "a", "src/c.ts": "c" }))).not.toBe(inputsStamp(globs, files({ "src/a.ts": "a", "src/b.ts": "c" })));
  });

  test("a removed input, a skipped unreadable one, a ./ glob, a dotfile and another worktree", () => {
    const globs = ["src/**"];
    const both = inputsStamp(globs, files({ "src/a.ts": "a", "src/b.ts": "b" }));
    expect(inputsStamp(globs, files({ "src/a.ts": "a" }))).not.toBe(both);
    expect(inputsStamp(globs, { list: () => ["src/a.ts", "src/b.ts"], read: (p) => (p === "src/b.ts" ? undefined : Buffer.from("a")) })).toBe(inputsStamp(globs, files({ "src/a.ts": "a" })));
    expect(inputsStamp(["./package.json"], files({ "package.json": "1" }))).toStartWith("inputs:");
    expect(inputsStamp(["**"], files({ ".github/x": "1" }))).toStartWith("inputs:");
    expect(inputsStamp(globs, files({ "src/a.ts": "a" }), "/ws/one")).not.toBe(inputsStamp(globs, files({ "src/a.ts": "a" }), "/ws/two"));
  });

  test("other globs are another stamp, and no match is undefined", () => {
    const f = files({ "a.txt": "1" });
    expect(inputsStamp(["a.txt"], f)).not.toBe(inputsStamp(["*.txt"], f));
    expect(inputsStamp(["nothing/**"], f)).toBeUndefined();
    expect(inputsStamp(["a.txt"], { list: () => ["a.txt"], read: () => undefined })).toBeUndefined();
  });

  test("a stamp is a pass like a tree: hit, miss on change, never from a failure", () => {
    const globs = ["src/**"];
    const s1 = inputsStamp(globs, files({ "src/a.ts": "a" })) ?? "";
    const s2 = inputsStamp(globs, files({ "src/a.ts": "b" })) ?? "";
    const store = withPass({}, "app", "just import", s1, 1);
    expect(passedOn(store, "app", "just import", s1)).toBe(true);
    expect(passedOn(store, "app", "just import", s2)).toBe(false);
    expect(shouldRecord(1, s1, s1)).toBe(false);
    expect(shouldRecord(0, s1, s2)).toBe(false);
  });
});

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

  test("long commands that differ only at the end have separate keys", () => {
    const base = `vitest run ${"a/very/long/spec/path.test.ts ".repeat(30)}`;
    expect(base.length).toBeGreaterThan(600);
    const store = withPass({}, "app", `${base}one.test.ts`, "t1", 1);
    expect(passedOn(store, "app", `${base}one.test.ts`, "t1")).toBe(true);
    expect(passedOn(store, "app", `${base}two.test.ts`, "t1")).toBe(false);
    expect(Object.keys(store).every((k) => /^[0-9a-f]{64}$/.test(k))).toBe(true);
  });

  test("the same command in another directory is another check", () => {
    const store = withPass({}, "app", "vitest run ./unit.test.ts", "t1", 1, "packages/a");
    expect(passedOn(store, "app", "vitest run ./unit.test.ts", "t1", "packages/a")).toBe(true);
    expect(passedOn(store, "app", "vitest run ./unit.test.ts", "t1", "packages/b")).toBe(false);
    expect(passedOn(store, "app", "vitest run ./unit.test.ts", "t1")).toBe(false);
  });

  test("a pass records only when the run passed and the tree did not change under it", () => {
    expect(shouldRecord(0, "t1", "t1")).toBe(true);
    expect(shouldRecord(1, "t1", "t1")).toBe(false);
    expect(shouldRecord(0, "t1", "t2")).toBe(false);
    expect(shouldRecord(0, "t1", undefined)).toBe(false);
    expect(shouldRecord(0, undefined, undefined)).toBe(false);
  });
});

describe("ref stamps", () => {
  const at = (m: Record<string, string>) => (ref: string) => m[ref];

  test("refsIn finds origin words and the value of --changed, --base and --since", () => {
    expect(refsIn("vitest run --changed origin/main")).toEqual(["origin/main"]);
    expect(refsIn("nx affected -t lint --base=origin/main")).toEqual(["origin/main"]);
    expect(refsIn("nx affected -t lint --base main")).toEqual(["main"]);
    expect(refsIn("vitest run --changed")).toEqual([]);
    expect(refsIn("vitest run --changed --reporter dot")).toEqual([]);
    expect(refsIn("just lint")).toEqual([]);
    expect(refsIn("vitest run --changed=origin/main")).toEqual(["origin/main"]);
    expect(refsIn("vitest run --since origin/main")).toEqual(["origin/main"]);
    expect(refsIn("nx affected --base='origin/main'")).toEqual(["origin/main"]);
    expect(refsIn("nx affected --base=origin/main --since origin/main")).toEqual(["origin/main"]);
  });

  test("resolveRef reads a real ref, and gives undefined for a missing one or a path", () => {
    const dir = mkdtempSync(join(tmpdir(), "ref-"));
    const git = (...a: string[]) => execFileSync("git", ["-C", dir, "-c", "user.name=t", "-c", "user.email=t@t", ...a], { encoding: "utf8" }).trim();
    git("init", "-q", "-b", "main");
    writeFileSync(join(dir, "a"), "1");
    git("add", "a");
    git("commit", "-q", "-m", "one");
    const first = git("rev-parse", "HEAD");
    expect(resolveRef(dir, "main")).toBe(first);
    writeFileSync(join(dir, "a"), "2");
    git("commit", "-q", "-am", "two");
    expect(resolveRef(dir, "main")).not.toBe(first);
    expect(resolveRef(dir, "origin/gone")).toBeUndefined();
    expect(resolveRef(dir, "a")).toBeUndefined();
  });

  test("same tree and same ref commit give the same stamp; a moved ref or tree does not", () => {
    const cmd = "vitest run --changed origin/main";
    const a = refStamp("t1", cmd, at({ "origin/main": "c1" }));
    expect(a).toBeDefined();
    expect(refStamp("t1", cmd, at({ "origin/main": "c1" }))).toBe(a);
    expect(refStamp("t1", cmd, at({ "origin/main": "c2" }))).not.toBe(a);
    expect(refStamp("t2", cmd, at({ "origin/main": "c1" }))).not.toBe(a);
  });

  test("a ref that does not resolve, or a ref flag with no ref, gives no reuse", () => {
    expect(refStamp("t1", "vitest run --changed origin/gone", at({}))).toBeUndefined();
    expect(refStamp("t1", "vitest run --changed", at({}))).toBeUndefined();
  });

  test("a hit needs the pass recorded under the same ref stamp", () => {
    const cmd = "nx affected -t lint --base=origin/main";
    const s1 = refStamp("t1", cmd, at({ "origin/main": "c1" })) ?? "";
    const s2 = refStamp("t1", cmd, at({ "origin/main": "c2" })) ?? "";
    const store = withPass({}, "app", cmd, s1, 1);
    expect(passedOn(store, "app", cmd, s1)).toBe(true);
    expect(passedOn(store, "app", cmd, s2)).toBe(false);
  });
});
