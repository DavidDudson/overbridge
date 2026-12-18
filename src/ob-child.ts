import { bounded } from "./bounded";
import { timeoutMs } from "./timeouts";
import { errorMessage, log, spawnCwd } from "./util";

/** The `ob` binary: `OVERBRIDGE_OB`, else `ob` on PATH. Throws when neither exists. */
export function obBinary(what: string): string {
  const ob = process.env.OVERBRIDGE_OB || Bun.which("ob");

  if (!ob) throw new Error(`${what}: the ob binary is not installed (set OVERBRIDGE_OB or put ob on PATH)`);

  return ob;
}

/** Run `ob <args>` in a detached child, so its scans and signals never hold up the caller. The TS CLI has no such command, so `selfCommand()` (which may be the TS entry) is not used. Resolves to its exit code; a missing `ob` rejects. */
export async function startObCommand(args: readonly string[]): Promise<number> {
  const proc = Bun.spawn({ cmd: [obBinary(`overbridge ${args.join(" ")}`), ...args], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });

  return bounded(proc, timeoutMs("pass"));
}

/** `ob top refresh --ws <ws>` arguments. */
const topRefreshArgs = (ws: string, force: boolean): string[] => ["top", "refresh", "--ws", ws, ...(force ? ["--force"] : [])];

/** How long one top refresh may run before it is killed. */
const TOP_REFRESH_LIMIT_MS = 120_000;

export interface TopRefreshResult {
  code: number;
  /** The refresh's message row, or the reason it failed. */
  stderr: string;
}

/** Rewrite `<meta>/top/<ws>.json` with `ob top refresh`, off the caller's thread. A missing `ob` rejects. */
export async function refreshTopChild(ws: string, force = false): Promise<TopRefreshResult> {
  const args = topRefreshArgs(ws, force);
  const child = Bun.spawn({ cmd: [obBinary("overbridge top refresh"), ...args], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "pipe", timeout: TOP_REFRESH_LIMIT_MS, killSignal: "SIGKILL" });
  const [stderr, code] = await Promise.all([new Response(child.stderr).text(), child.exited]);

  return { code, stderr: stderr.trim() };
}

/** `refreshTopChild`, blocking, for the commands that refresh one workspace's cache before they read it. False when the refresh did not run to success (logged, never thrown): the cache they read is then the last one. */
export function refreshTopSync(ws: string, force = false): boolean {
  try {
    const run = Bun.spawnSync({ cmd: [obBinary("overbridge top refresh"), ...topRefreshArgs(ws, force)], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "pipe", timeout: TOP_REFRESH_LIMIT_MS, killSignal: "SIGKILL" });
    const text = run.stderr.toString().trim();

    if (text) log(text);

    return run.exitCode === 0;
  } catch (e) {
    log(`top refresh of ${ws} failed: ${errorMessage(e)}`);

    return false;
  }
}

/** How long one sweep may run before it is killed. */
const SWEEP_LIMIT_MS = 600_000;

/** `ob top sweep`, off the caller's thread. Rejects when `ob` is missing or the sweep failed, with its last stderr line. */
export async function sweepChild(): Promise<void> {
  const child = Bun.spawn({ cmd: [obBinary("overbridge top sweep"), "top", "sweep"], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "pipe", timeout: SWEEP_LIMIT_MS, killSignal: "SIGKILL" });
  const [stderr, code] = await Promise.all([new Response(child.stderr).text(), child.exited]);

  if (code !== 0) throw new Error(stderr.trim().split("\n").pop() || `top sweep exited ${code}`);
}
