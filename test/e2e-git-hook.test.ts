import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ensureGitHooks, hookSource, preCommitRun } from "../src/git-hook";
import { defaultPreCommit, hooksPathEnv, LINT_STAGED_RUN } from "../src/pre-commit";
import { CLI } from "./helpers/e2e";

let tmp: string;
let agentHooks: string;

const baseEnv = () => ({
  PATH: process.env.PATH ?? "/usr/bin:/bin",
  HOME: tmp,
  OVERBRIDGE_ROOT: join(tmp, "root"),
  OVERBRIDGE_SELF: `${process.execPath} ${CLI}`,
  GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_CONFIG_NOSYSTEM: "1",
  GIT_AUTHOR_NAME: "t",
  GIT_AUTHOR_EMAIL: "t@t",
  GIT_COMMITTER_NAME: "t",
  GIT_COMMITTER_EMAIL: "t@t",
});

const agentEnv = () => ({ ...baseEnv(), ...hooksPathEnv({}, agentHooks) });

function git(args: string[], cwd: string, env = baseEnv()) {
  const p = Bun.spawnSync({ cmd: ["git", ...args], cwd, env, stdout: "pipe", stderr: "pipe" });

  return { code: p.exitCode, err: p.stderr.toString() };
}

function hook(dir: string, name: string, body: string) {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, name), `#!/bin/sh\n${body}\n`);
  chmodSync(join(dir, name), 0o755);
}

/** A repo whose hooks folder is `hooks/`: a failing pre-commit that runs lint-staged, and a commit-msg that refuses "bad". */
function repo(name: string, config = ""): string {
  const dir = join(tmp, name);
  git(["init", "-q", "-b", "main", dir], tmp);
  git(["config", "core.hooksPath", "hooks"], dir);
  hook(join(dir, "hooks"), "pre-commit", "pnpm lint-staged\necho pre-commit ran >&2; exit 1");
  hook(join(dir, "hooks"), "commit-msg", 'grep -q bad "$1" && { echo commit-msg refused >&2; exit 1; }; exit 0');

  if (config) {
    writeFileSync(join(dir, "overbridge.yml"), config);
  }

  return dir;
}

beforeAll(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "ob-git-hook-")));
  const saved = { root: process.env.OVERBRIDGE_ROOT, self: process.env.OVERBRIDGE_SELF };
  process.env.OVERBRIDGE_ROOT = join(tmp, "root");
  process.env.OVERBRIDGE_SELF = `${process.execPath} ${CLI}`;
  agentHooks = ensureGitHooks();
  process.env.OVERBRIDGE_ROOT = saved.root;
  process.env.OVERBRIDGE_SELF = saved.self;
});

afterAll(() => rmSync(tmp, { recursive: true, force: true }));

describe("agent commits through overbridge's hooks folder", () => {
  test("pre-commit is skipped when overbridge.yml replaces it, and commit-msg still runs", () => {
    const dir = repo("replaced", "pre-commit:\n  run: lint-staged --diff={base}...HEAD\n");
    const ok = git(["commit", "-q", "--allow-empty", "-m", "good"], dir, agentEnv());
    expect(ok.code).toBe(0);
    expect(ok.err).toContain("skipped the pre-commit hook");
    expect(ok.err).not.toContain("pre-commit ran");

    const refused = git(["commit", "-q", "--allow-empty", "-m", "bad"], dir, agentEnv());
    expect(refused.code).not.toBe(0);
    expect(refused.err).toContain("commit-msg refused");
  });

  test("pre-commit.skip false runs the hook on an agent commit", () => {
    const dir = repo("kept", "pre-commit:\n  skip: false\n");
    const r = git(["commit", "-q", "--allow-empty", "-m", "good"], dir, agentEnv());
    expect(r.code).not.toBe(0);
    expect(r.err).toContain("pre-commit ran");
  });

  test("a hook overbridge does not recognise runs on an agent commit", () => {
    const dir = repo("unknown");
    const r = git(["commit", "-q", "--allow-empty", "-m", "good"], dir, agentEnv());
    expect(r.code).not.toBe(0);
    expect(r.err).toContain("pre-commit ran");
  });

  test("a commit outside the agent's env runs every hook", () => {
    const dir = repo("user", "pre-commit:\n  run: lint-staged --diff={base}...HEAD\n");
    const r = git(["commit", "-q", "--allow-empty", "-m", "good"], dir);
    expect(r.code).not.toBe(0);
    expect(r.err).toContain("pre-commit ran");
  });

  test("a repo with no hooks commits through the folder", () => {
    const dir = join(tmp, "plain");
    git(["init", "-q", "-b", "main", dir], tmp);
    expect(git(["commit", "-q", "--allow-empty", "-m", "bad"], dir, agentEnv()).code).toBe(0);
  });
});

describe("preCommitRun and hookSource", () => {
  test("a husky 9 hooks folder reads the script one folder up", () => {
    const dir = join(tmp, "husky");
    git(["init", "-q", "-b", "main", dir], tmp);
    git(["config", "core.hooksPath", ".husky/_"], dir);
    hook(join(dir, ".husky", "_"), "pre-commit", '. "$(dirname "$0")/h"');
    hook(join(dir, ".husky", "_"), "h", "exit 0");
    writeFileSync(join(dir, ".husky", "pre-commit"), "pnpm lint-staged\n");
    expect(hookSource(join(dir, ".husky", "_"), "pre-commit")).toBe("pnpm lint-staged\n");
    expect(preCommitRun(dir, defaultPreCommit(), baseEnv())).toBe(LINT_STAGED_RUN);
  });

  test("no runnable pre-commit hook means nothing replaces it", () => {
    const dir = join(tmp, "none");
    git(["init", "-q", "-b", "main", dir], tmp);
    expect(preCommitRun(dir, { skip: true, run: "x" }, baseEnv())).toBeUndefined();
  });
});
