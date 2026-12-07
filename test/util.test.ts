import { afterEach, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { overlapping, run, runAsync, spawnCwd, TIMED_OUT_CODE } from "../src/util";

const start = process.cwd();

afterEach(() => process.chdir(start));

/** chdir into a fresh temp dir, then delete it, as `rm` does under a running sidebar pane. */
function strandInDeletedDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "ob-gone-"));
  process.chdir(dir);
  rmSync(dir, { recursive: true });

  return dir;
}

test("spawnCwd keeps an explicit cwd", () => {
  expect(spawnCwd("/somewhere")).toBe("/somewhere");
});

test("spawnCwd keeps the process cwd while it exists", () => {
  expect(spawnCwd()).toBe(process.cwd());
});

test("spawnCwd falls back to home once the process cwd is deleted", () => {
  strandInDeletedDir();
  expect(spawnCwd()).toBe(homedir());
});

test("run still spawns after the process cwd is deleted", () => {
  strandInDeletedDir();
  expect(run(["true"]).ok).toBe(true);
});

test("runAsync returns the output and exit code, as run does", async () => {
  expect(await runAsync(["sh", "-c", "echo out; echo err >&2; exit 3"])).toEqual({ ok: false, code: 3, stdout: "out", stderr: "err" });
});

test("runAsync kills a command that outlives its timeout and says so", async () => {
  const r = await runAsync(["sleep", "5"], { timeoutMs: 50 });
  expect(r).toMatchObject({ ok: false, code: TIMED_OUT_CODE, stderr: "sleep timed out after 0.05s" });
});

test("overlapping swaps the blocking run for runAsync and leaves any other runner alone", () => {
  const fake = () => ({ ok: true, code: 0, stdout: "", stderr: "" });
  expect(overlapping(run)).toBe(runAsync);
  expect(overlapping(fake)).toBe(fake);
});
