import { existsSync, readFileSync } from "node:fs";
import { isAbsolute, relative, resolve } from "node:path";
import { commit, type CommitResult } from "./commit";
import { repoOf } from "./paths";
import { loadRepoConfig } from "./project-config";
import { shellInvocation } from "./shell";
import { shipPrepare } from "./ship-run";
import { fail, run, spawnCwd } from "./util";

/** The real git behind `overbridge commit`, run in the current worktree. */
export function commitRun(paths: string[], messageFile: string): CommitResult {
  const dir = run(["git", "rev-parse", "--show-toplevel"]).stdout || fail("run this from inside a repo worktree");
  const repo = repoOf(dir);
  const file = isAbsolute(messageFile) ? messageFile : resolve(process.cwd(), messageFile);
  const git = (args: string[]) => run(["git", ...args], { cwd: dir });

  if (!existsSync(file)) fail(`message file ${messageFile} does not exist`);
  const spec = loadRepoConfig(dir, repo).shell;

  // paths are named from where the caller stands; git runs at the top level
  const fromTop = paths.map((p) => (isAbsolute(p) ? p : relative(dir, resolve(process.cwd(), p)) || p));

  return commit(fromTop, {
    git,
    messageFile: file,
    message: () => readFileSync(file, "utf8"),
    hooks: () => git(["config", "core.hooksPath"]).ok || existsSync(git(["rev-parse", "--git-path", "hooks/pre-commit"]).stdout.replace(/^(?!\/)/, dir + "/")),
    shell: (argv) => {
      const inv = shellInvocation(repo ?? "", dir, spec, argv, dir);
      const p = Bun.spawnSync({ cmd: inv.cmd, cwd: spawnCwd(inv.cwd), env: { ...process.env, ...inv.env }, stdout: "pipe", stderr: "pipe" });

      return { ok: p.exitCode === 0, code: p.exitCode ?? 1, stdout: p.stdout.toString().trim(), stderr: p.stderr.toString().trim() };
    },
    prepare: shipPrepare,
  });
}
