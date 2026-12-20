import { describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFileSync } from "node:child_process";
import { FAILURE_MAX_AGE_MS, checkStoreLock, KEPT_PASSES, TAIL_CHARS, TAIL_LINES, TEST_FAILURE_MAX_AGE_MS, TailBuffer, cacheableExit, checkKind, networkFailure, replayLine, ReplayScope, failedOn, failureKind, failureMarker, failuresFile, inputsStamp, passedOn, passesFile, readFailures, readPasses, recordFailure, recordPass, refStamp, refsIn, resolveRef, shouldRecord, withFailure, withPass } from "../src/check-pass";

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
    const store = withPass({}, { repo: "app", command: "just import" }, s1, 1);
    expect(passedOn(store, "app", "just import", s1)).toBe(true);
    expect(passedOn(store, "app", "just import", s2)).toBe(false);
    expect(shouldRecord(1, s1, s1)).toBe(false);
    expect(shouldRecord(0, s1, s2)).toBe(false);
  });
});

describe("check passes", () => {
  test("a pass matches only the same repo, command and tree", () => {
    const store = withPass({}, { repo: "app", command: "just test" }, "t1", 1);
    expect(passedOn(store, "app", "just test", "t1")).toBe(true);
    expect(passedOn(store, "app", "just test", "t2")).toBe(false);
    expect(passedOn(store, "app", "just lint", "t1")).toBe(false);
    expect(passedOn(store, "other", "just test", "t1")).toBe(false);
  });

  test("a later pass replaces the earlier tree", () => {
    const store = withPass(withPass({}, { repo: "app", command: "c" }, "t1", 1), { repo: "app", command: "c" }, "t2", 2);
    expect(passedOn(store, "app", "c", "t1")).toBe(false);
    expect(passedOn(store, "app", "c", "t2")).toBe(true);
  });

  test("keeps only the newest passes", () => {
    const store = Array.from({ length: KEPT_PASSES + 5 }, (_, i) => i).reduce((s, i) => withPass(s, { repo: "app", command: `c${i}` }, "t", i), {});
    expect(Object.keys(store)).toHaveLength(KEPT_PASSES);
    expect(passedOn(store, "app", "c0", "t")).toBe(false);
    expect(passedOn(store, "app", `c${KEPT_PASSES + 4}`, "t")).toBe(true);
  });

  test("round-trips through the file, and a missing or broken file reads as empty", () => {
    const meta = mkdtempSync(join(tmpdir(), "pass-"));
    expect(readPasses(meta)).toEqual({});
    recordPass(meta, { repo: "app", command: "just test" }, "t1", 5);
    expect(passedOn(readPasses(meta), "app", "just test", "t1")).toBe(true);
    writeFileSync(passesFile(meta), "{not json");
    expect(readPasses(meta)).toEqual({});
    writeFileSync(passesFile(meta), JSON.stringify({ k: { tree: 3 }, j: "x" }));
    expect(readPasses(meta)).toEqual({});
  });

  test("recording takes the store lock, over a stale one, and leaves none behind", () => {
    const meta = mkdtempSync(join(tmpdir(), "pass-"));
    const lock = checkStoreLock(meta);
    writeFileSync(lock, "");
    utimesSync(lock, 1, 1);
    recordPass(meta, { repo: "app", command: "a" }, "t1", 5);
    recordFailure(meta, "app", "b", { tree: "t2", atMs: 1, exit: 1, tail: "boom" });
    expect(existsSync(lock)).toBe(false);
    expect(passedOn(readPasses(meta), "app", "a", "t1")).toBe(true);
    expect(Object.keys(readFailures(meta))).toHaveLength(1);
  });

  test("long commands that differ only at the end have separate keys", () => {
    const base = `vitest run ${"a/very/long/spec/path.test.ts ".repeat(30)}`;
    expect(base.length).toBeGreaterThan(600);
    const store = withPass({}, { repo: "app", command: `${base}one.test.ts` }, "t1", 1);
    expect(passedOn(store, "app", `${base}one.test.ts`, "t1")).toBe(true);
    expect(passedOn(store, "app", `${base}two.test.ts`, "t1")).toBe(false);
    expect(Object.keys(store).every((k) => /^[0-9a-f]{64}$/.test(k))).toBe(true);
  });

  test("the same command in another directory is another check", () => {
    const store = withPass({}, { repo: "app", command: "vitest run ./unit.test.ts", dir: "packages/a" }, "t1", 1);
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

describe("failure cache", () => {
  const meta = () => mkdtempSync(join(tmpdir(), "failures-"));
  const stamped = Math.trunc(Date.now());
  const failure = (tree: string, exit = 1) => ({ tree, atMs: stamped, exit, tail: "boom" });

  test("a failure replays only on the stamp it failed on, per command and directory", () => {
    const m = meta();
    recordFailure(m, "app", "vitest run a.ts", failure("t1", 2));
    const store = readFailures(m);
    expect(failedOn(store, { repo: "app", command: "vitest run a.ts" }, "t1")).toEqual(failure("t1", 2));
    expect(failedOn(store, { repo: "app", command: "vitest run a.ts" }, "t2")).toBeUndefined();
    expect(failedOn(store, { repo: "app", command: "vitest run b.ts" }, "t1")).toBeUndefined();
    expect(failedOn(store, { repo: "app", command: "vitest run a.ts", dir: "sub" }, "t1")).toBeUndefined();
  });

  test("a failure older than FAILURE_MAX_AGE_MS is not replayed", () => {
    const store = withFailure({}, "app", "x", { ...failure("t1"), atMs: 1_000 });
    expect(failedOn(store, { repo: "app", command: "x" }, "t1", 1_000 + FAILURE_MAX_AGE_MS - 1)).toBeDefined();
    expect(failedOn(store, { repo: "app", command: "x" }, "t1", 1_000 + FAILURE_MAX_AGE_MS)).toBeUndefined();
  });

  test("a test command is replayed for a shorter time than other checks", () => {
    const at = (c: string) => withFailure({}, "app", c, { ...failure("t1"), atMs: 1_000 });
    expect(failedOn(at("vitest run a.ts"), { repo: "app", command: "vitest run a.ts" }, "t1", 1_000 + TEST_FAILURE_MAX_AGE_MS - 1)).toBeDefined();
    expect(failedOn(at("vitest run a.ts"), { repo: "app", command: "vitest run a.ts" }, "t1", 1_000 + TEST_FAILURE_MAX_AGE_MS)).toBeUndefined();
    expect(failedOn(at("tsc --noEmit"), { repo: "app", command: "tsc --noEmit" }, "t1", 1_000 + TEST_FAILURE_MAX_AGE_MS)).toBeDefined();
  });

  test("a pass (no failure) clears the entry, and a new failure replaces it", () => {
    const m = meta();
    recordFailure(m, "app", "x", failure("t1"));
    recordFailure(m, "app", "x", failure("t2", 2));
    expect(failedOn(readFailures(m), { repo: "app", command: "x" }, "t2")?.exit).toBe(2);
    expect(failedOn(readFailures(m), { repo: "app", command: "x" }, "t1")).toBeUndefined();
    recordFailure(m, "app", "x", undefined);
    expect(readFailures(m)).toEqual({});
  });

  test("the file is private, and a missing or corrupt one reads as empty", () => {
    const m = meta();
    expect(readFailures(m)).toEqual({});
    recordFailure(m, "app", "x", failure("t1"));
    expect(statSync(failuresFile(m)).mode & 0o777).toBe(0o600);
    writeFileSync(failuresFile(m), '{"k":{"tree":1},"j":[');
    expect(readFailures(m)).toEqual({});
    writeFileSync(failuresFile(m), '{"k":{"tree":1}}');
    expect(readFailures(m)).toEqual({});
  });

  test("keeps at most KEPT_PASSES entries, dropping the oldest", () => {
    let store = {};

    for (let i = 0; i < KEPT_PASSES + 3; i++) store = withFailure(store, "app", `c${i}`, failure("t"));
    expect(Object.keys(store)).toHaveLength(KEPT_PASSES);
    expect(failedOn(store, { repo: "app", command: "c0" }, "t")).toBeUndefined();
    expect(failedOn(store, { repo: "app", command: `c${KEPT_PASSES + 2}` }, "t")).toBeDefined();
  });

  test.each<[number, boolean]>([[0, false], [1, true], [2, true], [3, false], [75, false], [124, false], [126, false], [127, false], [137, false], [143, false]])("exit %d cacheable: %p", (code, ok) => expect(cacheableExit(code)).toBe(ok));

  test("a network failure is never replayed, even with exit 1", () => {
    expect(networkFailure("FetchError: request to https://registry failed, reason: getaddrinfo ENOTFOUND registry")).toBe(true);
    expect(networkFailure("ERR_SOCKET_TIMEOUT while fetching")).toBe(true);
    expect(networkFailure("src/a.ts(3,1): error TS2304: Cannot find name 'x'.")).toBe(false);
    const store = withFailure({}, "app", "x", { ...failure("t1"), tail: "npm ERR! code ECONNRESET" });
    expect(failedOn(store, { repo: "app", command: "x" }, "t1")).toBeUndefined();
  });

  test("a stored failure with an exit other than 1 or 2 is not replayed", () => {
    expect(failedOn(withFailure({}, "app", "x", failure("t1", 3)), { repo: "app", command: "x" }, "t1")).toBeUndefined();
    expect(failedOn(withFailure({}, "app", "x", failure("t1", 124)), { repo: "app", command: "x" }, "t1")).toBeUndefined();
  });
});

describe("failure replay text", () => {
  test("the replay's first line says it is a replay and that --force reruns it", () => {
    const line = replayLine(2, 3 * 60_000, ReplayScope.Inputs, "tsc --noEmit");
    expect(line).toStartWith("overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit 2 3 min ago on these exact inputs");
    expect(line).toEndWith(": tsc --noEmit");
    expect(replayLine(1, -5, ReplayScope.Tree, "x")).toContain("exit 1 0 min ago on this exact tree");
  });

  test("the tail keeps the last lines and bounds the bytes", () => {
    const t = new TailBuffer();
    t.push(Array.from({ length: 200 }, (_, i) => `line ${i}`).join("\n") + "\n");
    const lines = t.tail().split("\n");
    expect(lines).toHaveLength(TAIL_LINES);
    expect(lines.at(-1)).toBe("line 199");
    const long = new TailBuffer();
    long.push("x".repeat(100_000));
    expect(long.tail().length).toBeLessThanOrEqual(TAIL_CHARS);
    expect(new TailBuffer().tail()).toBe("");
  });

  test("the kind of a failed check comes from its command", () => {
    expect(checkKind("tsc --noEmit")).toBe("typecheck");
    expect(checkKind("nx run web:typecheck")).toBe("typecheck");
    expect(checkKind("oxlint src")).toBe("lint");
    expect(checkKind("vitest run src/a.test.ts")).toBe("test");
    expect(checkKind("bun test x")).toBe("test");
    expect(checkKind("pnpm build")).toBe("build");
    expect(checkKind("bun install")).toBe("other");
    expect(failureKind(1, "vitest run a.ts")).toBe("test");
    expect(failureKind(75, "vitest run a.ts")).toBe("queue");
    expect(failureKind(124, "vitest run a.ts")).toBe("timeout");
    expect(failureKind(137, "vitest run a.ts")).toBe("killed");
    expect(failureKind(143, "tsc")).toBe("killed");
    expect(failureMarker("lint", false)).toBe("overbridge check failed [lint]");
    expect(failureMarker("test", true)).toBe("overbridge check failed [test unchanged]");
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
    const store = withPass({}, { repo: "app", command: cmd }, s1, 1);
    expect(passedOn(store, "app", cmd, s1)).toBe(true);
    expect(passedOn(store, "app", cmd, s2)).toBe(false);
  });
});
