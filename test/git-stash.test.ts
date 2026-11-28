import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { hasStash } from "../src/git";

const ENV = { ...process.env, GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t", GIT_CONFIG_GLOBAL: "/dev/null" };
let tmp: string;
let wt: string;

function git(...args: string[]): string {
  const p = Bun.spawnSync({ cmd: ["git", ...args], cwd: wt, env: ENV, stdout: "pipe", stderr: "pipe" });

  if (p.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${p.stderr}`);

  return p.stdout.toString().trim();
}

/** Stash one tracked change on the current branch; `message` makes git write `On <branch>:`, none makes it `WIP on <branch>:`. */
function stash(message?: string) {
  writeFileSync(join(wt, "f.txt"), `${Math.random()}`);
  git(...(message ? ["stash", "push", "-m", message] : ["stash", "push"]));
}

beforeEach(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "ob-stash-")));
  wt = join(tmp, "wt");
  Bun.spawnSync({ cmd: ["git", "init", "-q", "-b", "feat/1", wt], env: ENV });
  writeFileSync(join(wt, "f.txt"), "base");
  git("add", "f.txt");
  git("commit", "-q", "-m", "base");
});

afterEach(() => rmSync(tmp, { recursive: true, force: true }));

describe("hasStash", () => {
  test("false with no stash", () => {
    expect(hasStash(wt, ["feat/1"])).toBe(false);
  });

  test.each([
    ["with a message", "keep"],
    ["without a message", undefined],
  ])("true for a stash %s on the claimed branch", (_, message) => {
    stash(message);
    expect(hasStash(wt, ["feat/1"])).toBe(true);
  });

  test("true for a stash on the checked-out branch even when the claim names another", () => {
    stash("keep");
    expect(hasStash(wt, ["feat/other"])).toBe(true);
  });

  test("false for a stash another branch made, which includes one whose name starts with this branch's", () => {
    git("switch", "-q", "-c", "feat/10");
    stash("keep");
    git("switch", "-q", "feat/1");
    expect(hasStash(wt, ["feat/1"])).toBe(false);
  });

  test("true for a stash made on a detached HEAD", () => {
    git("switch", "-q", "--detach");
    stash();
    expect(hasStash(wt, [undefined])).toBe(true);
  });

  test("false for a worktree that is gone, true when git cannot list", () => {
    expect(hasStash(join(tmp, "missing"), ["feat/1"])).toBe(false);
    expect(hasStash(tmp, ["feat/1"])).toBe(true);
  });
});
