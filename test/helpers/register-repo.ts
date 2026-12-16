import { appendRepo } from "../../src/config";
import { barePath } from "../../src/paths";
import { must } from "../../src/util";

/** Register `name` at `url` as `overbridge repo add` does (that command is Rust now): a bare clone and a `repos.toml` block. */
export function registerRepo(name: string, url: string, branch?: string) {
  const spec = { name, url, defaultBranch: branch };
  const bare = barePath(name);

  must(["git", "clone", "--bare", url, bare]);
  must(["git", "-C", bare, "config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"]);
  must(["git", "-C", bare, "fetch", "origin", "--prune", "--quiet"]);
  appendRepo(spec);
}
