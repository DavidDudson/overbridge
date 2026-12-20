import { DEFAULT_TIMEOUT_SECONDS } from "./bounded";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { withLockFile } from "./state";
import { isRecord, isString } from "./util";

/**
 * Which worktree tree each `overbridge check` command last passed on, in `<meta>/check-passes.json`. A check that already
 * passed on exactly this content (`worktreeTree`: HEAD plus every change, untracked files included) has nothing new to
 * say, so `overbridge check` answers it from here instead of queueing the run again. `--force` runs it anyway.
 *
 * A command with `check-inputs` globs is stamped by the content of just the files they match (`inputsStamp`), so an edit
 * elsewhere in the tree does not rerun it. The stamp is stored where the tree would be, under an `inputs:` prefix.
 *
 * Failures are cached the same way, so an unchanged failing check is not rerun either.
 */

interface Pass {
  tree: string;
  atMs: number;
}

export type PassStore = Readonly<Record<string, Pass>>;

/** Commands remembered: enough for every repo's usual set, few enough to stay one small file. */
export const KEPT_PASSES = 500;

export const passesFile = (meta: string) => join(meta, "check-passes.json");

/** The one lock both stores change under, so two checks ending together lose no entry. */
export const checkStoreLock = (meta: string) => join(meta, "check-store.lock");

const HELD = "check store is locked; a lost entry only costs a rerun";

/** Give up on the lock after this long: a lost entry only costs a rerun. */
const STORE_LOCK_WAIT_MS = 5_000;

const isPass = (v: unknown): v is Pass => isRecord(v) && isString(v.tree) && Number.isFinite(v.atMs);

/** The store in `meta`; empty when missing or unreadable, since a lost pass only costs a rerun. */
export function readPasses(meta: string): PassStore {
  try {
    const parsed: unknown = JSON.parse(readFileSync(passesFile(meta), "utf8"));

    return isRecord(parsed) ? Object.fromEntries(Object.entries(parsed).flatMap(([k, v]): [string, Pass][] => (isPass(v) ? [[k, v]] : []))) : {};
  } catch {
    return {};
  }
}

/** What `inputsStamp` reads: the repo's tracked and untracked (not ignored) paths, and one file's bytes (undefined when gone). */
export interface InputsDeps {
  list(): string[];
  read(path: string): Uint8Array | undefined;
}

/**
 * The stamp of the files `globs` match: a digest of the globs, then each matching path with its content digest, in path order.
 * Undefined when nothing matches, since a misspelt glob would otherwise reuse a pass forever. `salt` goes into the digest: the pass store
 * is shared by every workspace, and a command's effect (an install) lives in its own worktree, so the worktree path is the salt.
 */
export function inputsStamp(globs: readonly string[], deps: InputsDeps, salt = ""): string | undefined {
  // a leading `./` never matches a git path
  const matchers = globs.map((g) => new Bun.Glob(g.replace(/^(?:\.\/)+/, "")));

  const paths = deps
    .list()
    .filter((p) => matchers.some((m) => m.match(p)))
    .sort();

  const hash = createHash("sha256").update(JSON.stringify([salt, globs]));
  let found = 0;

  for (const path of paths) {
    const bytes = deps.read(path);

    if (bytes === undefined) continue;

    found++;

    hash.update(`\0${path}\0`).update(createHash("sha256").update(bytes).digest());
  }

  return found === 0 ? undefined : `inputs:${hash.digest("hex")}`;
}

/** The largest `git ls-files` listing read; a bigger one gives no stamp, so no reuse. */
const LS_FILES_MAX_BYTES = 256 * 1024 * 1024;

/** The longest a local `git` query here may take before it is killed. */
const GIT_QUERY_TIMEOUT_MS = DEFAULT_TIMEOUT_SECONDS.git * 1000;

/** `inputsStamp` over a real worktree. A failed `git ls-files` gives undefined (no reuse). */
export function worktreeInputsStamp(dir: string, globs: readonly string[]): string | undefined {
  try {
    const out = execFileSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: dir, encoding: "utf8", maxBuffer: LS_FILES_MAX_BYTES, timeout: GIT_QUERY_TIMEOUT_MS });

    return inputsStamp(
      globs,
      {
      list: () => [...new Set(out.split("\0").filter(Boolean))],
      read: (p) => {
        try {
          return readFileSync(join(dir, p));
        } catch {
          return undefined;
        }
      },
      },
      dir,
    );
  } catch {
    return undefined;
  }
}

/** Whether a command may read a git ref (`--changed`, `--base`, `--since`, `--related`, an `origin/` word); one definition for the gate and `refsIn`. */
export const READS_A_REF = /\borigin\/|--(?:changed|base|since|related)\b|=origin\b/;

/** The git refs a command names: `origin/x` words and the value of `--changed`, `--base` or `--since` (`=` or a space). Empty for none. */
export function refsIn(command: string): string[] {
  const words = command.split(/\s+/).map((w) => w.replace(/^['"]|['"]$/g, ""));
  const refs = new Set<string>();

  words.forEach((w, i) => {
    const flag = /^--(?:changed|base|since)(?:=(.*))?$/.exec(w);

    if (flag) {
      const value = (flag[1] ?? words[i + 1])?.replace(/^['"]|['"]$/g, "");

      if (value && !value.startsWith("-")) refs.add(value);

      return;
    }

    const at = w.indexOf("origin/");

    if (at >= 0 && /^[\w./=-]*$/.test(w)) refs.add(w.slice(at));
  });

  return [...refs].sort();
}

/**
 * The stamp of a command that names git refs: `tree` plus what each ref resolves to, so a moved ref (a fetch) is another stamp.
 * Undefined, so no reuse, when the command names no ref (a ref flag with no ref) or a ref does not resolve. Call it only for a command matching `READS_A_REF`.
 */
export function refStamp(tree: string, command: string, resolve: (ref: string) => string | undefined): string | undefined {
  const refs = refsIn(command);

  if (refs.length === 0) return undefined;

  const shas: string[] = [];

  for (const ref of refs) {
    const sha = resolve(ref);

    if (sha === undefined) return undefined;
    shas.push(`${ref}=${sha}`);
  }

  return `${tree}+refs:${createHash("sha256").update(JSON.stringify(shas)).digest("hex")}`;
}

/** The commit `ref` names in `dir`; undefined when it does not resolve. */
export function resolveRef(dir: string, ref: string): string | undefined {
  try {
    return execFileSync("git", ["-C", dir, "rev-parse", "--verify", "--quiet", `${ref}^{commit}`], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], timeout: GIT_QUERY_TIMEOUT_MS }).trim() || undefined;
  } catch {
    return undefined;
  }
}

/** The store key: repo, execution directory and a digest of the complete command (never the raw command, and never truncated). */
const passKey = (target: PassTarget): string => createHash("sha256").update(JSON.stringify([target.repo, target.dir ?? "", target.command])).digest("hex");

/** What a pass or failure is stored for: the command, the repo it ran in and its repo-relative directory (the root when absent). */
interface PassTarget {
  repo: string;
  command: string;
  dir?: string;
}

/** Whether a run that started on tree `before` may record a pass: it passed and the worktree did not change under it. */
export const shouldRecord = (code: number, before: string | undefined, after: string | undefined): boolean => code === 0 && before !== undefined && after === before;

/** Whether exactly `command` in `repo`, run from repo-relative `dir`, last passed on `tree`. */
export const passedOn = (store: PassStore, repo: string, command: string, tree: string, dir = ""): boolean => store[passKey({ repo, dir, command })]?.tree === tree;

/** `store` with `command`'s pass on `tree` recorded, the oldest dropped past `KEPT_PASSES`. */
export function withPass(store: PassStore, target: PassTarget, tree: string, atMs: number): PassStore {
  const key = passKey(target);

  return Object.fromEntries([...Object.entries(store).filter(([k]) => k !== key), [key, { tree, atMs }] as const].slice(-KEPT_PASSES));
}

/** Record a pass under the store lock. Never throws. */
export function recordPass(meta: string, target: PassTarget, tree: string, atMs = Date.now()) {
  try {
    withLockFile(checkStoreLock(meta), HELD, () => {
      const tmp = `${passesFile(meta)}.${process.pid}.tmp`;
      writeFileSync(tmp, JSON.stringify(withPass(readPasses(meta), target, tree, atMs)) + "\n");
      renameSync(tmp, passesFile(meta));
    }, STORE_LOCK_WAIT_MS);
  } catch {
    // best effort
  }
}

/**
 * The failing counterpart of the pass store, in `<meta>/check-failures.json` (0600: the tail is the command's own output). A check that
 * failed on exactly this stamp fails again, so a rerun on an unchanged stamp prints the cached failure instead of queueing it. The stamp
 * and key are the pass store's, so `check-inputs` globs apply. `--fresh` and `--force` skip it; a pass clears it.
 */
export interface Failure {
  tree: string;
  atMs: number;
  exit: number;
  /** The last lines the run printed (`TailBuffer`). */
  tail: string;
}

export type FailureStore = Readonly<Record<string, Failure>>;

export const failuresFile = (meta: string) => join(meta, "check-failures.json");

const isFailure = (v: unknown): v is Failure => isRecord(v) && isString(v.tree) && isString(v.tail) && Number.isFinite(v.atMs) && Number.isFinite(v.exit);

/** The failure store in `meta`; empty when missing or unreadable, since a lost failure only costs a rerun. */
export function readFailures(meta: string): FailureStore {
  try {
    const parsed: unknown = JSON.parse(readFileSync(failuresFile(meta), "utf8"));

    return isRecord(parsed) ? Object.fromEntries(Object.entries(parsed).flatMap(([k, v]): [string, Failure][] => (isFailure(v) ? [[k, v]] : []))) : {};
  } catch {
    return {};
  }
}

/** The failure to replay for exactly `command` in `repo`, run from repo-relative `dir`, on `tree`, if it is younger than its kind's limit. A passing rerun on the same stamp is a pass, which is answered before this is read. */
export function failedOn(store: FailureStore, target: PassTarget, tree: string, nowMs = Date.now()): Failure | undefined {
  const f = store[passKey(target)];
  const limit = checkKind(target.command) === "test" ? TEST_FAILURE_MAX_AGE_MS : FAILURE_MAX_AGE_MS;

  return f?.tree === tree && nowMs - f.atMs < limit && replayableFailure(f.exit, f.tail) ? f : undefined;
}

/** Exits that say nothing about the inputs: no turn in the queue (75), the time limit (124), a stall or kill (137) and any signal (128+). */
export const cacheableExit = (code: number): boolean => code === 1 || code === 2;

const NETWORK_FAILURE = /ECONNREFUSED|ECONNRESET|ETIMEDOUT|ENOTFOUND|EAI_AGAIN|ENETUNREACH|EHOSTUNREACH|ERR_SOCKET_TIMEOUT|socket hang up|FetchError|getaddrinfo|could not resolve host|network is unreachable|connection (?:refused|reset|timed out)|TLS handshake timeout/i;

export const networkFailure = (tail: string): boolean => NETWORK_FAILURE.test(tail);

export const replayableFailure = (code: number, tail: string): boolean => cacheableExit(code) && !networkFailure(tail);

export const ReplayScope = { Tree: "this exact tree", Inputs: "these exact inputs" } as const;

export type ReplayScope = (typeof ReplayScope)[keyof typeof ReplayScope];

export const replayLine = (exit: number, ageMs: number, scope: ReplayScope, command: string): string =>
  `overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit ${exit} ${Math.max(0, Math.round(ageMs / 60_000))} min ago on ${scope}; ignored files and the environment are not compared: ${command}`;

/** How long a failure is replayed: what it depended on besides the tree (an install, a service) may have changed since. */
export const FAILURE_MAX_AGE_MS = 10 * 60_000;

/** The same for a test command, the one kind that flakes on an unchanged tree. */
export const TEST_FAILURE_MAX_AGE_MS = 2 * 60_000;

/** `store` with the failure recorded, or, with `failure` undefined, the command's entry dropped. */
export function withFailure(store: FailureStore, repo: string, command: string, failure: Failure | undefined, dir = ""): FailureStore {
  const key = passKey({ repo, dir, command });
  const rest = Object.entries(store).filter(([k]) => k !== key);

  return Object.fromEntries((failure ? [...rest, [key, failure] as const] : rest).slice(-KEPT_PASSES));
}

/** Record a failure (`failure`) or clear the command's entry (a pass). Never throws. */
export function recordFailure(meta: string, repo: string, command: string, failure: Failure | undefined, dir = "") {
  try {
    withLockFile(checkStoreLock(meta), HELD, () => {
      const store = readFailures(meta);

      if (!failure && !(passKey({ repo, dir, command }) in store)) return;

      const tmp = `${failuresFile(meta)}.${process.pid}.tmp`;
      writeFileSync(tmp, JSON.stringify(withFailure(store, repo, command, failure, dir)) + "\n", { mode: 0o600 });
      renameSync(tmp, failuresFile(meta));
    }, STORE_LOCK_WAIT_MS);
  } catch {
    // best effort
  }
}

/** The lines and characters of output kept per failure. */
export const TAIL_LINES = 40;
export const TAIL_CHARS = 4_000;

/** What the buffer holds before it trims, so a long line still leaves whole lines to cut from. */
const BUFFER_CHARS = TAIL_CHARS * 4;

/** The last `TAIL_LINES` lines (at most `TAIL_CHARS`) of what a run printed, fed in chunks. */
export class TailBuffer {
  private text = "";

  /** A buffer that sets this keeps the output off the terminal (`check --quiet|--tail|--grep` print a filtered view at the end). */
  readonly silent: boolean = false;

  push(chunk: string): void {
    this.text += chunk;

    if (this.text.length > BUFFER_CHARS) this.text = this.text.slice(-BUFFER_CHARS);
  }

  tail(): string {
    const lines = this.text.replace(/\r\n?/g, "\n").trimEnd().split("\n").slice(-TAIL_LINES).join("\n");

    return lines.length > TAIL_CHARS ? lines.slice(-TAIL_CHARS) : lines;
  }
}

/** What a failed check was, from its command by a rough word match: the class `history --by failures` shows (`check <kind>`). */
export function checkKind(command: string): string {
  const c = command.toLowerCase();

  if (/\b(?:tsc|typecheck|type-check|mypy|pyright|cargo check)\b/.test(c)) return "typecheck";

  if (/\b(?:lint|eslint|oxlint|biome|ruff|clippy|prettier|format|fmt)\b/.test(c)) return "lint";

  if (/\b(?:test|tests|vitest|jest|pytest|spec)\b/.test(c)) return "test";

  if (/\b(?:build|compile|bundle)\b/.test(c)) return "build";

  return "other";
}

/** The kind of a failed run: what stopped it when it did not fail by itself (queue give-up, time limit, stall or signal), else the command's. */
export function failureKind(code: number, command: string): string {
  if (code === 75) return "queue";

  if (code === 124) return "timeout";

  return code >= 128 ? "killed" : checkKind(command);
}

/** The last line a failed check prints, for the hook's failure class (`failureClass` in `bash-pattern.ts` parses this exact shape). */
export const failureMarker = (kind: string, replayed: boolean): string => `overbridge check failed [${kind}${replayed ? " unchanged" : ""}]`;
