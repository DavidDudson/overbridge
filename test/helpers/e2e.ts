import { afterAll, beforeAll, setDefaultTimeout } from "bun:test";
import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { HELD_ENV } from "../../src/check-tickets";
import { initRoot, registerRepo } from "./register-repo";
import { tsCli } from "./new-workspace";

/** The CLI the end-to-end suites drive; each suite runs it against its own temp `OVERBRIDGE_ROOT` and a local bare "remote". */
export const CLI = join(import.meta.dir, "..", "..", "src", "cli.ts");

// Live bindings: `useE2e()` sets them before each suite's tests, and importers read the current values.
export let tmp: string;
export let root: string;
export let remote: string;

/** Without the held marker, so the suite's own checks queue when it runs inside `overbridge check`. */
export const inherited = () => Object.fromEntries(Object.entries(process.env).filter(([key]) => key !== HELD_ENV));

/**
 * The command that runs the CLI: `bun src/cli.ts`, or the Rust `ob` binary when OVERBRIDGE_E2E_BIN names one. `ob` runs the
 * commands it ported itself and execs the TypeScript CLI (`OVERBRIDGE_TS`) for the rest.
 */
export const cliCmd = (): string[] => (process.env.OVERBRIDGE_E2E_BIN ? [process.env.OVERBRIDGE_E2E_BIN] : [process.execPath, CLI]);

/** `checkCmd` as one shell word list, for a check that runs a nested check. */
export const checkShell = () => checkCmd().map((word) => `'${word.replaceAll("'", "'\\''")}'`).join(" ");

/** The same command as one shell word list, for a test that runs the CLI from inside a shell command. */
export const cliShell = () => cliCmd().map((word) => `'${word.replaceAll("'", "'\\''")}'`).join(" ");

/** `check` has no TypeScript arm: it runs through the `ob` the suite names (`OVERBRIDGE_E2E_BIN`, else `OVERBRIDGE_OB`). */
export const checkCmd = (): string[] => [process.env.OVERBRIDGE_E2E_BIN || process.env.OVERBRIDGE_OB || "ob"];

const rustEnv = (): Record<string, string> => ({ OVERBRIDGE_TS: join(import.meta.dir, "ts-cli.sh") });

export const env = () => ({
  ...inherited(),
  ...rustEnv(),
  OVERBRIDGE_ROOT: root,
  OVERBRIDGE_NAME: "",
  OVERBRIDGE_HOOK_BIN: "/bin/ob-hook", // the scaffold writes no hooks without a hook binary
  OVERBRIDGE_IDE: "", // file links follow it when no ide is configured
  CLAUDECODE: "", // the suite may run inside Claude Code; this marks a caller as an agent
  XDG_CACHE_HOME: join(tmp, "cache"),
  GIT_AUTHOR_NAME: "t",
  GIT_AUTHOR_EMAIL: "t@t",
  GIT_COMMITTER_NAME: "t",
  GIT_COMMITTER_EMAIL: "t@t",
  GIT_CONFIG_GLOBAL: "/dev/null",
});

export function ws(args: string[], cwd = tmp) {
  const cmd = process.env.OVERBRIDGE_E2E_BIN ? [...cliCmd(), ...args] : args[0] === "check" ? [...checkCmd(), ...args] : tsCli(args);
  const p = Bun.spawnSync({ cmd, cwd, env: env(), stdout: "pipe", stderr: "pipe" });

  return { code: p.exitCode, out: p.stdout.toString(), err: p.stderr.toString() };
}

export function sh(cmd: string[], cwd: string) {
  const p = Bun.spawnSync({ cmd, cwd, env: env(), stdout: "pipe", stderr: "pipe" });

  if (p.exitCode !== 0) throw new Error(`${cmd.join(" ")}: ${p.stderr}`);

  return p.stdout.toString().trim();
}

/**
 * Bun's 5 s default is under what these tests need on a loaded runner: each drives many CLI processes (the slowest, explore sync and
 * thaw, pass in 2.5-3.8 s on an idle macOS runner), and a timeout leaves the test's synchronous child running into the next test.
 */
export const E2E_TEST_MS = 30_000;

/** Register a temp root, a source repo and its bare remote for the calling suite; `init` also runs `init` and registers the repo as `app`. */
export function useE2e({ init }: { init: boolean }) {
  setDefaultTimeout(E2E_TEST_MS);

  beforeAll(() => {
    tmp = realpathSync(mkdtempSync(join(tmpdir(), "ws-test-")));
    root = join(tmp, "workspaces");
    const src = join(tmp, "src");
    sh(["git", "init", "-q", "-b", "main", src], tmp);
    sh(["git", "commit", "-q", "--allow-empty", "-m", "init"], src);
    sh(["git", "branch", "existing"], src);
    remote = join(tmp, "remote.git");
    sh(["git", "clone", "-q", "--bare", src, remote], tmp);

    if (init) {
      initRoot(root);
      registerRepo("app", remote, undefined, root);
    }
  });

  afterAll(() => rmSync(tmp, { recursive: true, force: true }));
}
