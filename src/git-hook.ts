import { accessSync, chmodSync, constants, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { metaDir, selfCommand } from "./paths";
import { type EnvVars, GIT_HOOKS, hookScript, hooksPathEnv, type PreCommitConfig, replacementOf, SKIPPED_HOOK, withoutHooksPath } from "./pre-commit";
import { shellQuote } from "./util";

/**
 * `overbridge git-hook <hook>`: the agent's git runs every hook through `<meta>/git-hooks` (`core.hooksPath`, set only in the
 * agent's env), which forwards each to the repo's own hook, except a pre-commit hook that `pre-commit` in `overbridge.yml`
 * replaces with a run before shipping (`overbridge check <repo> --pre-commit`).
 */

export const gitHooksDir = (): string => join(metaDir(), "git-hooks");

/** Write the forwarding scripts (only those that changed) and return their folder. */
export function ensureGitHooks(): string {
  const dir = gitHooksDir();
  mkdirSync(dir, { recursive: true });
  const self = selfCommand();

  for (const hook of GIT_HOOKS) {
    const path = join(dir, hook);
    const text = hookScript(self, hook, shellQuote);

    if (!existsSync(path) || readFileSync(path, "utf8") !== text) {
      writeFileSync(path, text);
    }

    chmodSync(path, 0o755);
  }

  return dir;
}

/** The env entries that send an agent's git hooks through `<meta>/git-hooks`. */
export const agentGitEnv = (env: EnvVars) => hooksPathEnv(env, ensureGitHooks());

const gitOut = (args: string[], cwd: string, env: EnvVars): string => {
  const p = Bun.spawnSync({ cmd: ["git", ...args], cwd, env, stdout: "pipe", stderr: "pipe" });

  return p.exitCode === 0 ? p.stdout.toString().trim() : "";
};

/** The folder the repo's own hooks live in: its `core.hooksPath` (relative to the worktree's top), else `hooks` in the common git dir. */
export function repoHooksDir(cwd: string, env: EnvVars): string | undefined {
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

/** What replaces the pre-commit hook of the repo at `worktree` (`{base}` not filled in), or undefined when its commits run the hook. */
export function preCommitRun(worktree: string, config: PreCommitConfig, env: EnvVars = process.env): string | undefined {
  const dir = repoHooksDir(worktree, withoutHooksPath(env, gitHooksDir()));

  if (!dir || !runnable(join(dir, SKIPPED_HOOK))) {
    return undefined;
  }

  return replacementOf(config, hookSource(dir, SKIPPED_HOOK));
}

async function skippedBy(cwd: string, hooksDir: string): Promise<string | undefined> {
  const { loadRepoConfig } = await import("./project-config");

  return replacementOf(loadRepoConfig(cwd).preCommit, hookSource(hooksDir, SKIPPED_HOOK));
}

export async function gitHookMain(args: readonly string[]): Promise<number> {
  const [hook, ...rest] = args;

  if (!hook) {
    process.stderr.write("usage: overbridge git-hook <hook> [args...] (git runs this; see core.hooksPath)\n");

    return 2;
  }

  const ours = gitHooksDir();
  const env = withoutHooksPath(process.env, ours);
  const cwd = process.cwd();
  const dir = repoHooksDir(cwd, env);

  if (!dir || resolve(dir) === resolve(ours)) {
    return 0;
  }

  const path = join(dir, hook);

  if (!runnable(path)) {
    return 0;
  }

  if (hook === SKIPPED_HOOK) {
    // a config that cannot load runs the hook as usual
    const run = await skippedBy(cwd, dir).catch(() => undefined);

    if (run) {
      process.stderr.write(`overbridge: skipped the ${hook} hook on this agent commit; \`overbridge check <repo> --pre-commit\` runs \`${run}\` once before shipping\n`);

      return 0;
    }
  }

  const child = Bun.spawn({ cmd: [path, ...rest], cwd, env, stdin: "inherit", stdout: "inherit", stderr: "inherit" });

  return (await child.exited) ?? 1;
}
