import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { RunResult } from "../../src/util";

const IDENTITY = { GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@x", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@x", GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_SYSTEM: "/dev/null" };

const GIT_LOCATION_VARS = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE", "GIT_PREFIX"];

/** The environment git runs in: ours without any variable that points git at another repo, plus a fixed identity. */
const gitEnv = () => ({ ...Object.fromEntries(Object.entries(process.env).filter(([k]) => !GIT_LOCATION_VARS.includes(k))), ...IDENTITY });

export interface Fixture {
  /** The clone under test. */
  dir: string;
  /** A second clone, to push from as someone else. */
  other: string;
  git: (args: string[], cwd?: string) => RunResult;
  /** Write `file` and commit it in `cwd` (default: the clone under test). */
  commit: (file: string, text: string, cwd?: string) => void;
}

/** A bare "origin" with `main` holding one commit, and two clones of it. */
export function gitFixture(): Fixture {
  const base = mkdtempSync(join(tmpdir(), "ob-git-"));
  const origin = join(base, "origin.git");
  const dir = join(base, "work");
  const other = join(base, "other");

  const git = (args: string[], cwd = dir): RunResult => {
    const p = Bun.spawnSync({ cmd: ["git", ...args], cwd, env: gitEnv(), stdout: "pipe", stderr: "pipe" });

    return { ok: p.exitCode === 0, code: p.exitCode ?? 1, stdout: p.stdout.toString().trim(), stderr: p.stderr.toString().trim() };
  };

  const commit = (file: string, text: string, cwd = dir) => {
    mkdirSync(cwd, { recursive: true });
    writeFileSync(join(cwd, file), text);
    git(["add", "-A"], cwd);
    git(["commit", "-q", "-m", `edit ${file}`], cwd);
  };

  mkdirSync(origin);
  git(["init", "-q", "--bare", "-b", "main", origin], base);
  git(["clone", "-q", origin, dir], base);
  commit("a.txt", "1\n");
  git(["push", "-q", "origin", "HEAD:main"]);
  git(["clone", "-q", origin, other], base);

  return { dir, other, git, commit };
}
