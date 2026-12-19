import { type RepoSpec } from "./config";
import * as git from "./git";
import { barePath } from "./paths";
import { resolveCommitted } from "./config-read";
import { CONFIG_FILE, type ProjectConfig } from "./project-config";
import { run } from "./util";

/**
 * The repo's `overbridge.yml` as committed on its default branch, so no worktree has to exist yet, with
 * the root config's layers applied.
 */
export function committedConfig(spec: RepoSpec): ProjectConfig {
  const file = `${spec.name}:${CONFIG_FILE}`;
  const r = run(["git", "-C", barePath(spec.name), "show", `origin/${git.defaultBranch(spec)}:${CONFIG_FILE}`]);

  return resolveCommitted(r.ok ? r.stdout : undefined, spec.name, file);
}
