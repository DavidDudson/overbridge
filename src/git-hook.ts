import { accessSync, chmodSync, constants, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { selfCommand, wsTmpPath } from "./paths";
import { type EnvVars, GIT_HOOKS, type HookFacts, hookScript, hooksPathEnv, type PreCommitConfig, replacementOf, SKIPPED_HOOK, withoutHooksPath } from "./pre-commit";
import { isRecord, isString, shellQuote } from "./util";

/**
 * `overbridge git-hook --dir <folder> <hook>`: an agent's git runs every hook through its workspace's hooks folder
 * (`core.hooksPath`, set only in the agent's env), which forwards each to the repo's own hook. A pre-commit hook that
 * `pre-commit` in `overbridge.yml` replaces is skipped, and `pre-push` runs the replacement
 * (`overbridge check <repo> --pre-commit`) first, so no push leaves without it.
 */

/** The hook that runs the skipped hook's replacement before anything leaves the machine. */
const PUSH_HOOK = "pre-push";

/** The agent's hooks folder for workspace `ws`; inside its tmp folder, so removing the workspace removes it. */
const gitHooksDir = (ws: string): string => join(wsTmpPath(ws), "git-hooks");

/** Write the forwarding scripts (only those that changed) and return their folder. */
export function ensureGitHooks(ws: string): string {
  const dir = gitHooksDir(ws);
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const self = selfCommand();

  for (const hook of GIT_HOOKS) {
    const path = join(dir, hook);
    const text = hookScript(self, dir, hook, shellQuote);

    if (!existsSync(path) || readFileSync(path, "utf8") !== text) {
      writeFileSync(path, text);
    }

    chmodSync(path, 0o755);
  }

  return dir;
}

const gitOut = (args: string[], cwd: string, env: EnvVars): string => {
  const p = Bun.spawnSync({ cmd: ["git", ...args], cwd, env, stdout: "pipe", stderr: "pipe" });

  return p.exitCode === 0 ? p.stdout.toString().trim() : "";
};

/** The folder the repo's own hooks live in: its `core.hooksPath` (relative to the worktree's top), else `hooks` in the common git dir. */
function repoHooksDir(cwd: string, env: EnvVars): string | undefined {
  const top = gitOut(["rev-parse", "--show-toplevel"], cwd, env) || cwd;
  const configured = gitOut(["config", "--path", "core.hooksPath"], cwd, env);

  if (configured) {
    return resolve(top, configured);
  }

  const common = gitOut(["rev-parse", "--git-common-dir"], cwd, env);

  return common ? resolve(cwd, common, "hooks") : undefined;
}

const runnable = (path: string): boolean => {
  try {
    accessSync(path, constants.X_OK);

    return true;
  } catch {
    return false;
  }
};

/** The script that holds the hook's commands: husky 9 keeps it in the folder above its `_` hooks folder. */
export function hookSource(hooksDir: string, hook: string): string | undefined {
  const husky = basename(hooksDir) === "_" && existsSync(join(hooksDir, "h"));
  const path = husky ? join(dirname(hooksDir), hook) : join(hooksDir, hook);

  return existsSync(path) ? readFileSync(path, "utf8") : undefined;
}

function factsOf(worktree: string): HookFacts {
  const manifest = join(worktree, "node_modules", "lint-staged", "package.json");

  try {
    const manifestJson: unknown = JSON.parse(readFileSync(manifest, "utf8"));
    const version = isRecord(manifestJson) ? manifestJson.version : undefined;

    return { lintStagedVersion: isString(version) ? version : undefined };
  } catch {
    return { lintStagedVersion: undefined };
  }
}

/** What replaces the runnable pre-commit hook in `hooksDir` of the repo at `worktree`, or undefined when its commits run the hook. */
function replacementIn(worktree: string, hooksDir: string, config: PreCommitConfig): string | undefined {
  if (!runnable(join(hooksDir, SKIPPED_HOOK))) {
    return undefined;
  }

  return replacementOf(config, hookSource(hooksDir, SKIPPED_HOOK), factsOf(worktree));
}

/** What replaces the pre-commit hook of the repo at `worktree` (`{base}` not filled in), or undefined when its commits run the hook. */
export function preCommitReplacement(worktree: string, config: PreCommitConfig, env: EnvVars = process.env): string | undefined {
  const dir = repoHooksDir(worktree, env);

  return dir ? replacementIn(worktree, dir, config) : undefined;
}

/**
 * The env entries that send the agent's git hooks of workspace `ws` through its hooks folder: none when no repo in
 * `worktrees` has a pre-commit hook to replace, so `pre-commit.skip: false` (a root `defaults` too) leaves git alone.
 */
export function agentGitEnv(ws: string, env: EnvVars, worktrees: readonly { dir: string; config: PreCommitConfig }[]) {
  const ours = gitHooksDir(ws);
  const clean = withoutHooksPath(env, ours);

  if (!worktrees.some((w) => preCommitReplacement(w.dir, w.config, clean) !== undefined)) {
    return {};
  }

  return hooksPathEnv(env, ensureGitHooks(ws));
}

async function configuredReplacement(top: string, hooksDir: string): Promise<string | undefined> {
  const { loadRepoConfig } = await import("./config-read");

  return replacementIn(top, hooksDir, loadRepoConfig(top).preCommit);
}

const status = (cwd: string, env: EnvVars): string => gitOut(["status", "--porcelain"], cwd, env);

/** `check` is served by the `ob` binary only: the one the caller names, else the one on PATH. */
const obBinary = (): string | undefined => process.env.OVERBRIDGE_OB || process.env.OVERBRIDGE_E2E_BIN || Bun.which("ob") || undefined;

/** Run the replacement through `overbridge check` before a push; a failure, or files it changed, stops the push. */
async function checkBeforePush(top: string, env: EnvVars, replacement: string): Promise<number> {
  const bin = obBinary();

  if (!bin) {
    process.stderr.write("overbridge: the push stopped because `check` needs the ob binary; set OVERBRIDGE_OB or put ob on PATH\n");

    return 1;
  }

  const before = status(top, env);
  const child = Bun.spawn({ cmd: [bin, "check", "--pre-commit"], cwd: top, env, stdin: "ignore", stdout: "inherit", stderr: "inherit" });
  const code = (await child.exited) ?? 1;

  if (code !== 0) {
    process.stderr.write(`overbridge: the push stopped because the pre-commit tools (\`${replacement}\`) failed; fix the cause, commit, and push again\n`);

    return code;
  }

  if (status(top, env) !== before) {
    process.stderr.write("overbridge: the push stopped because the pre-commit tools changed files; commit them and push again\n");

    return 1;
  }

  return 0;
}

const replacementFor = (hook: string, top: string, dir: string): Promise<string | undefined> =>
  hook === SKIPPED_HOOK || hook === PUSH_HOOK ? configuredReplacement(top, dir).catch(() => undefined) : Promise.resolve(undefined);

export async function gitHookMain(args: readonly string[]): Promise<number> {
  const [flag, ours, hook, ...rest] = args;

  if (flag !== "--dir" || !ours || !hook) {
    process.stderr.write("usage: overbridge git-hook --dir <folder> <hook> [args...] (git runs this through core.hooksPath)\n");

    return 2;
  }

  const env = withoutHooksPath(process.env, ours);
  const cwd = process.cwd();
  const dir = repoHooksDir(cwd, env);

  if (!dir || resolve(dir) === resolve(ours)) {
    return 0;
  }

  const top = gitOut(["rev-parse", "--show-toplevel"], cwd, env) || cwd;
  // a config that cannot load leaves every hook as the repo wrote it
  const replacement = await replacementFor(hook, top, dir);

  if (replacement !== undefined && hook === SKIPPED_HOOK) {
    process.stderr.write(`overbridge: skipped the ${hook} hook on this agent commit; \`${replacement}\` runs once before the push (\`overbridge check <repo> --pre-commit\`)\n`);

    return 0;
  }

  if (replacement !== undefined && process.env.OVERBRIDGE_NAME) {
    const code = await checkBeforePush(top, env, replacement);

    if (code !== 0) {
      return code;
    }
  }

  const path = join(dir, hook);

  if (!runnable(path)) {
    return 0;
  }

  const child = Bun.spawn({ cmd: [path, ...rest], cwd, env, stdin: "inherit", stdout: "inherit", stderr: "inherit" });

  return (await child.exited) ?? 1;
}
