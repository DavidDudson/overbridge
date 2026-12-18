import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { withState } from "../src/state";
import { initRoot, registerRepo } from "./helpers/register-repo";

const CLI = join(import.meta.dir, "..", "src", "cli.ts");
const ENV_KEYS = ["OVERBRIDGE_ROOT", "OVERBRIDGE_SELF", "OVERBRIDGE_NAME", "TMUX", "XDG_CACHE_HOME", "GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL", "GIT_CONFIG_GLOBAL", "OVERBRIDGE_OB"] as const;
const saved = Object.fromEntries(ENV_KEYS.map((k) => [k, process.env[k]]));
let tmp: string;
let root: string;

function sh(cmd: string[], cwd: string) {
  const p = Bun.spawnSync({ cmd, cwd, env: process.env, stdout: "pipe", stderr: "pipe" });

  if (p.exitCode !== 0) {
    throw new Error(`${cmd.join(" ")}: ${p.stderr}`);
  }

  return p.stdout.toString().trim();
}

/** An `ob` that refreshes nothing and succeeds, so `rm` re-reads the cache the test wrote. */
const stubOb = () => {
  const file = join(tmpdir(), `stub-ob-${process.pid}`);
  writeFileSync(file, "#!/bin/sh\nexit 0\n", { mode: 0o755 });
  process.env.OVERBRIDGE_OB = file;
};

const ob = (args: string[]) => {
  stubOb();

  return sh([process.execPath, CLI, ...args], tmp);
};

/** A workspace whose `app` repo sits on a branch with one commit, claimed with PR 1. Returns that commit. */
function mergedWorkspace(ws: string): string {
  ob(["new", ws, "-r", "app"]);
  const wt = join(root, ws, "app");
  sh(["git", "switch", "-q", "-c", `feat/${ws}`], wt);
  sh(["git", "commit", "-q", "--allow-empty", "-m", "work"], wt);
  withState((s) => {
    s.workspaces[ws]!.repos.app = { branch: `feat/${ws}`, pr: 1 };
  });

  return sh(["git", "rev-parse", "HEAD"], wt);
}

/** Cache what `refreshTop` records once every PR merged at `head`. */
function cacheMerged(ws: string, head: string, at = Date.now()) {
  mkdirSync(join(root, ".overbridge", "top"), { recursive: true });
  writeFileSync(join(root, ".overbridge", "top", `${ws}.json`), JSON.stringify({ links: [], branches: { app: `feat/${ws}` }, merged: { app: head }, at }));
}

beforeAll(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-rm-merged-")));
  root = join(tmp, "workspaces");
  Object.assign(process.env, {
    OVERBRIDGE_ROOT: root,
    OVERBRIDGE_SELF: `${process.execPath} ${CLI}`,
    OVERBRIDGE_NAME: "",
    TMUX: "",
    XDG_CACHE_HOME: join(tmp, "cache"),
    GIT_AUTHOR_NAME: "t",
    GIT_AUTHOR_EMAIL: "t@t",
    GIT_COMMITTER_NAME: "t",
    GIT_COMMITTER_EMAIL: "t@t",
    GIT_CONFIG_GLOBAL: "/dev/null",
  });
  const src = join(tmp, "src");
  sh(["git", "init", "-q", "-b", "main", src], tmp);
  sh(["git", "commit", "-q", "--allow-empty", "-m", "init"], src);
  sh(["git", "clone", "-q", "--bare", src, join(tmp, "remote.git")], tmp);
  initRoot(root);
  registerRepo("app", join(tmp, "remote.git"), undefined, root);
});

afterAll(() => {
  ENV_KEYS.forEach((k) => {
    if (saved[k] === undefined) {
      delete process.env[k];
    } else {
      process.env[k] = saved[k];
    }
  });
  rmSync(tmp, { recursive: true, force: true });
});

describe("rm of a squash-merged workspace", () => {
  test("removes it when HEAD is contained in the merged PR head", () => {
    cacheMerged("rm1", mergedWorkspace("rm1"));
    ob(["rm", "rm1"]);
    expect(existsSync(join(root, "rm1"))).toBe(false);
  });

  test("refuses it when a commit sits past the merged PR head", () => {
    const head = mergedWorkspace("rm2");
    cacheMerged("rm2", head);
    sh(["git", "commit", "-q", "--allow-empty", "-m", "late"], join(root, "rm2", "app"));
    expect(() => ob(["rm", "rm2"])).toThrow("unpushed or unmerged commits");
    expect(existsSync(join(root, "rm2"))).toBe(true);
  });

  test("rm --begin refuses a workspace holding unsaved work, as the sweep asks it to", () => {
    const head = mergedWorkspace("rm3");
    cacheMerged("rm3", head);
    writeFileSync(join(root, "rm3", "app", "scratch.txt"), "x");
    expect(() => ob(["rm", "rm3", "--begin", "--cause", "merged", "--landing", "if-focused"])).toThrow("uncommitted changes or unpushed commits");
    expect(existsSync(join(root, "rm3"))).toBe(true);
  });
});
