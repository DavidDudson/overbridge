import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { countGhCmd } from "./job-meter";

export class OverbridgeError extends Error {}

export function fail(msg: string): never {
  throw new OverbridgeError(msg);
}

export type RunResult = { ok: boolean; code: number; stdout: string; stderr: string };

/**
 * The cwd to spawn a child in: `cwd` when given, else this process's cwd while it still exists, else home.
 * A long-lived pane (sidebar, top) keeps the cwd of a workspace that `rm` deleted, and posix_spawn then
 * fails with ENOENT on every child.
 */
export function spawnCwd(cwd?: string): string {
  if (cwd) return cwd;

  try {
    const here = process.cwd();

    if (existsSync(here)) return here;
  } catch {
    // Linux: process.cwd() throws once the directory is gone (macOS returns the stale path)
  }

  return homedir();
}

/** The longest `run` lets a command go before it kills it: a hung `git` or `gh` must not stall its caller for good. */
export const RUN_TIMEOUT_MS = 900_000;

export function run(cmd: string[], opts: { cwd?: string; timeoutMs?: number } = {}): RunResult {
  countGhCmd(cmd);
  const p = Bun.spawnSync({ cmd, cwd: spawnCwd(opts.cwd), stdout: "pipe", stderr: "pipe", timeout: opts.timeoutMs ?? RUN_TIMEOUT_MS });

  if (p.exitCode === null) {
    return { ok: false, code: TIMED_OUT_CODE, stdout: "", stderr: `${cmd[0]} timed out after ${(opts.timeoutMs ?? RUN_TIMEOUT_MS) / 1000}s` };
  }

  return {
    ok: p.exitCode === 0,
    code: p.exitCode,
    stdout: p.stdout.toString().trim(),
    stderr: p.stderr.toString().trim(),
  };
}

/** How long `runAsync` lets a command run before it kills it. */
export const RUN_ASYNC_TIMEOUT_MS = 30_000;

/** The exit code `runAsync` reports for a command it killed on its timeout, as `timeout(1)` does. */
export const TIMED_OUT_CODE = 124;

/** `run` without blocking, so several commands can be awaited together. Kills the command after `timeoutMs`, so one hung call cannot stall its callers. */
export async function runAsync(cmd: string[], opts: { cwd?: string; timeoutMs?: number } = {}): Promise<RunResult> {
  const timeoutMs = opts.timeoutMs ?? RUN_ASYNC_TIMEOUT_MS;
  countGhCmd(cmd);
  const p = Bun.spawn({ cmd, cwd: spawnCwd(opts.cwd), stdin: "ignore", stdout: "pipe", stderr: "pipe" });
  const timer = { fired: false };

  const kill = setTimeout(() => {
    timer.fired = true;
    p.kill();
  }, timeoutMs);

  try {
    const [stdout, stderr, code] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]);

    if (timer.fired) {
      return { ok: false, code: TIMED_OUT_CODE, stdout: "", stderr: `${cmd[0]} timed out after ${timeoutMs / 1000}s` };
    }

    return { ok: code === 0, code, stdout: stdout.trim(), stderr: stderr.trim() };
  } finally {
    clearTimeout(kill);
  }
}

/** A command runner that may answer now or later: `run`, `runAsync` or a test's fake. */
export type AnyRunner = (cmd: string[]) => RunResult | Promise<RunResult>;

/** The runner to use where calls should overlap: `runAsync` for the blocking `run`, any other runner (a test's fake) as it is. */
export const overlapping = (runner: AnyRunner): AnyRunner => (runner === run ? runAsync : runner);

/** Run a command, failing with its stderr if it exits non-zero. Returns trimmed stdout. */
export function must(cmd: string[], opts: { cwd?: string } = {}): string {
  const r = run(cmd, opts);

  if (!r.ok) fail(`\`${cmd.join(" ")}\` failed:\n${r.stderr || r.stdout}`);

  return r.stdout;
}

/** Run a command attached to the terminal and return its exit code. */
export function exec(cmd: string[], opts: { cwd?: string; env?: Record<string, string> } = {}): number {
  const p = Bun.spawnSync({
    cmd,
    cwd: spawnCwd(opts.cwd),
    env: { ...process.env, ...opts.env },
    stdin: "inherit",
    stdout: "inherit",
    stderr: "inherit",
  });

  return p.exitCode ?? 1;
}

export function shellQuote(arg: string): string {
  return /^[\w@%+=:,./-]+$/.test(arg) ? arg : `'${arg.replaceAll("'", `'\\''`)}'`;
}

export const naturalSort = (a: string, b: string) => a.localeCompare(b, undefined, { numeric: true });

/** A value a JSON or YAML document can hold. */
export type Json = string | number | boolean | null | Json[] | JsonObject;

/** A mapping in a JSON or YAML document. */
export interface JsonObject {
  [key: string]: Json;
}

const tagOf = (tag: string) => `[object ${tag}]`;

/** A plain object: what a JSON mapping parses to. */
export const isRecord = (v: unknown): v is JsonObject => Object.prototype.toString.call(v) === tagOf("Object");

/** A string, as a document scalar. */
export const isString = (v: unknown): v is string => Object.prototype.toString.call(v) === tagOf("String");

/** A number, as a document scalar. */
export const isNumber = (v: unknown): v is number => Object.prototype.toString.call(v) === tagOf("Number");

/** A boolean, as a document scalar. */
export const isBoolean = (v: unknown): v is boolean => Object.prototype.toString.call(v) === tagOf("Boolean");

/** What `v` is, for an error about a value that should have been something else: `null`, `missing`, `an array`, `a number`. */
export function describeValue<T>(v: T): string {
  if (v === null) return "null";

  if (v === undefined) return "missing";

  if (Array.isArray(v)) return "an array";
  const type = Object.prototype.toString.call(v).slice(8, -1).toLowerCase();

  return `${/^[aeiou]/.test(type) ? "an" : "a"} ${type}`;
}

/** The message of whatever was thrown; a non-Error throw is stringified. */
export const errorMessage = <T>(e: T): string => (e instanceof Error ? e.message : String(e));

export function log(msg: string) {
  console.error(msg);
}
