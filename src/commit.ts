import type { PreparedShip } from "./ship-prepare";
import { failureOf, type StatusFailure } from "./pr-status";
import type { RunResult } from "./util";

/**
 * `overbridge commit --paths a,b -F msg`: `ship-pr` step 4 as one call. It stages exactly the named paths (never `-A`, never a path that
 * looks like a secret), refuses anything else already staged, commits through the repo's dev shell so its hooks run, and returns the commit
 * with the `ship prepare` blob. Pure over injected deps.
 */

/** Paths that hold secrets or keys: refused by name, whatever the content. `.env.example` and public keys are fine. */
const SECRET_NAME = [/(^|\/)\.env(\.(?!example$|sample$|template$)[^/]*)?$/i, /\.(pem|key|p12|pfx|keystore|jks)$/i, /(^|\/)id_(rsa|dsa|ecdsa|ed25519)$/, /(^|\/)\.(npmrc|netrc|pgpass)$/, /(^|\/)(credentials|secrets?)([._-][^/]*)?\.(json|ya?ml|toml|ini)$/i, /(^|\/)\.git-credentials$/, /(^|\/)\.aws\/credentials$/, /\.(tfvars|tfstate)(\.backup)?$/i, /(^|\/)service[-_]?account[^/]*\.json$/i];

export const isSecretPath = (path: string): boolean => SECRET_NAME.some((re) => re.test(path));

/** Why a named path is not an exact path, or undefined when it is. */
export function pathProblem(path: string): string | undefined {
  if (path === "" || path === "." || path === "./") return "the whole tree is not a path: name the files";

  if (path.startsWith("/") || path.split("/").includes("..")) return "outside the worktree";

  if (/[*?[\]]/.test(path) || path.startsWith(":")) return "a glob or pathspec magic: name the files";

  return undefined;
}

export interface CommitDeps {
  git: (args: string[]) => RunResult;
  /** Run in the repo's dev shell, so the repo's hooks find their tools. */
  shell: (argv: string[]) => RunResult;
  /** The message file's text. */
  message: () => string;
  /** The file `git commit -F` reads. */
  messageFile: string;
  /** Whether the repo has a commit hook that will run. */
  hooks: () => boolean;
  prepare: () => PreparedShip;
}

export interface CommitDone {
  ok: true;
  sha: string;
  files: string[];
  hooks: "ran" | "none";
  prepare: PreparedShip;
  done: string[];
}

export type CommitResult = CommitDone | (StatusFailure & { files?: string[] });

const covered = (file: string, paths: string[]): boolean => paths.some((p) => file === p || file.startsWith(p.replace(/\/$/, "") + "/"));

const names = (r: RunResult): string[] => r.stdout.split("\n").filter(Boolean);

const AGAIN = "overbridge commit --paths <files> -F <message file>";

const TAIL_CHARS = 2000;

export function commit(paths: string[], deps: CommitDeps): CommitResult {
  const done: string[] = [];

  const stop = (step: string, error: string, next: string, files?: string[]): CommitResult => {
    const failure: StatusFailure & { files?: string[] } = failureOf(step, error, next, done);

    if (files !== undefined) failure.files = files;

    return failure;
  };

  if (paths.length === 0) return stop("paths", "no paths named", AGAIN);
  const badPath = paths.map((p) => [p, pathProblem(p)] as const).find(([, why]) => why !== undefined);

  if (badPath) return stop("paths", badPath[0] + ": " + badPath[1], AGAIN);
  const secrets = paths.filter(isSecretPath);

  if (secrets.length > 0) return stop("secrets", "looks like a secret: " + secrets.join(", "), "leave it out of --paths (and add it to .gitignore)", secrets);
  const message = deps.message().trim();

  if (message === "") return stop("message", "the message file is empty", AGAIN);
  const strays = names(deps.git(["diff", "--cached", "--name-only"])).filter((f) => !covered(f, paths));

  if (strays.length > 0) return stop("staged", "already staged, not named: " + strays.join(", "), "git restore --staged -- " + strays.join(" "), strays);
  const added = deps.git(["add", "--", ...paths]);

  if (!added.ok) return stop("stage", added.stderr || added.stdout || "git add failed", AGAIN);
  const files = names(deps.git(["diff", "--cached", "--name-only"]));

  if (files.length === 0) return stop("nothing", "nothing to commit in the named paths", "overbridge ship prepare");
  const staged = files.filter(isSecretPath);

  if (staged.length > 0) return stop("secrets", "staged files look like secrets: " + staged.join(", "), "git restore --staged -- " + staged.join(" "), staged);
  done.push("staged " + files.length + " file(s)");
  const hooks = deps.hooks() ? "ran" : "none";
  const made = deps.shell(["git", "commit", "-F", deps.messageFile]);

  if (!made.ok) {
    const out = (made.stdout + "\n" + made.stderr).trim();

    // the files stay staged: the next run names them again and a failed hook never needs an amend
    return stop("commit", out.length > TAIL_CHARS ? "…" + out.slice(-TAIL_CHARS) : out || "git commit failed", "fix the cause, then run " + AGAIN + " again: a new commit, never an amend");
  }

  done.push("committed");

  return { ok: true, sha: deps.git(["rev-parse", "--short", "HEAD"]).stdout, files, hooks, prepare: deps.prepare(), done };
}
