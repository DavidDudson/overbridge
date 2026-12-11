import { describe, expect, test } from "bun:test";
import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { ensureGitHooks } from "../src/git-hook";
import { hooksPathEnv } from "../src/pre-commit";
import { CLI, env, root, sh, ws, useE2e } from "./helpers/e2e";

useE2e({ init: true });

const QUEUE = "check-queue:\n  max-load-percent: 100000\n  max-cpu-percent: 100000\n";
const app = () => join(root, "pc", "app");

/** A failing pre-commit hook in `hooks/` and `pre-commit.run` set to `run`, written to the worktree. */
function setUp(run: string | undefined) {
  const hooks = join(app(), "hooks");
  mkdirSync(hooks, { recursive: true });
  writeFileSync(join(hooks, "pre-commit"), "#!/bin/sh\necho pre-commit ran >&2; exit 1\n");
  chmodSync(join(hooks, "pre-commit"), 0o755);
  sh(["git", "config", "core.hooksPath", "hooks"], app());
  writeFileSync(join(app(), "overbridge.yml"), `${QUEUE}${run === undefined ? "" : `pre-commit:\n  run: ${JSON.stringify(run)}\n`}`);
  sh(["git", "add", "-A"], app());
  sh(["git", "commit", "-q", "--no-verify", "--allow-empty", "-m", "set up"], app());
}

const check = (args: string[]) => ws(["check", "--ws", "pc", ...args], app());

/** The agent's env for workspace pc: its hooks folder and its name. */
function agentEnv() {
  const saved = { root: process.env.OVERBRIDGE_ROOT, self: process.env.OVERBRIDGE_SELF };
  process.env.OVERBRIDGE_ROOT = root;
  process.env.OVERBRIDGE_SELF = `${process.execPath} ${CLI}`;

  try {
    return { ...env(), ...hooksPathEnv({}, ensureGitHooks("pc")), OVERBRIDGE_NAME: "pc", OVERBRIDGE_SELF: `${process.execPath} ${CLI}` };
  } finally {
    // assigning undefined would leave the string "undefined" for every later file in this process
    for (const [key, value] of [["OVERBRIDGE_ROOT", saved.root], ["OVERBRIDGE_SELF", saved.self]] as const) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
  }
}

function git(args: string[]) {
  const p = Bun.spawnSync({ cmd: ["git", ...args], cwd: app(), env: agentEnv(), stdout: "pipe", stderr: "pipe" });

  return { code: p.exitCode, err: p.stderr.toString() };
}

describe("overbridge check --pre-commit", () => {
  test("a repo with no hook has nothing to run", () => {
    expect(ws(["new", "pc", "-r", "app"]).code).toBe(0);
    writeFileSync(join(app(), "overbridge.yml"), QUEUE);
    const r = check(["--pre-commit"]);
    expect(r.code).toBe(0);
    expect(r.err).toContain("nothing to run");
  });

  test("a run that is not one command is refused", () => {
    setUp("true && true");
    const r = check(["--pre-commit"]);
    expect(r.code).not.toBe(0);
    expect(r.err).toContain("is not one simple command");
  });

  test("{base} is the branch's base, --base overrides it, and a pass on the same commit is not run again", () => {
    setUp("echo base={base}");
    expect(check(["--pre-commit", "--base", "existing"]).out).toContain("base=existing");
    const first = check(["--pre-commit"]);
    expect(first.out).toContain("base=origin/main");
    const again = check(["--pre-commit"]);
    expect(again.code).toBe(0);
    expect(again.err).toContain("already passed on this commit and base");
  });

  test("an agent commit skips the hook, and its push runs the replacement first", () => {
    setUp("false");
    sh(["git", "checkout", "-q", "-b", "pc-push"], app());
    const commit = git(["commit", "-q", "--allow-empty", "-m", "x"]);
    expect(commit.code).toBe(0);
    expect(commit.err).toContain("skipped the pre-commit hook");
    const refused = git(["push", "-q", "origin", "HEAD:refs/heads/pc-push"]);
    expect(refused.code).not.toBe(0);
    expect(refused.err).toContain("the push stopped because the pre-commit tools");

    setUp("true");
    expect(git(["push", "-q", "origin", "HEAD:refs/heads/pc-push"]).code).toBe(0);
  }, 120_000);
});
