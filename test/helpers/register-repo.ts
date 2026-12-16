import { appendRepo } from "../../src/config";
import * as git from "../../src/git";

/** Register `name` at `url` as `overbridge repo add` does (that command is Rust now): a bare clone and a `repos.toml` block. */
export function registerRepo(name: string, url: string, branch?: string) {
  const spec = { name, url, defaultBranch: branch };
  git.ensureBare(spec);
  appendRepo(spec);
}
