/**
 * Run a synchronous scan with its network reads overlapped. The scan reads everything through one `exec`; a `gh` read
 * that is not answered yet is recorded and answered as a failure, the scan finishes, the recorded reads run together in a
 * bounded pool, and the scan runs again with their answers. It stops on a pass that missed nothing, so the result
 * comes from a pass that saw every answer and the classification code is the same code as the serial scan's.
 * Imports types only, so it stays pure and tests run it with a fake exec.
 */
import type { RunResult } from "./util";

export type Exec = (cmd: string[], cwd: string) => RunResult;

export type ExecAsync = (cmd: string[], cwd: string) => Promise<RunResult>;

/** How many `gh` reads run at once: well under GitHub's secondary limit, enough to hide the round trip of 25+ workspaces. */
export const READ_CONCURRENCY = 24;

/** A scan reaches a PR, then the PRs searched for its item, then each hit: a pass more than that means something is wrong, and the scan keeps what it has. */
export const MAX_ROUNDS = 6;

const PENDING: RunResult = { ok: false, code: 1, stdout: "", stderr: "read pending" };

/** The reads the scan skips for a merged PR: only issued once the PR read has answered. */
const isSearch = (cmd: string[]) => cmd[1] === "api" && (cmd[2] ?? "").startsWith("search/");

const isPrLookup = (cmd: string[]) => cmd[1] === "api" && /\/pulls(\/\d+|\?head=.*)$/.test(cmd[2] ?? "");

export interface RoundsOptions<T> {
  /** One whole scan, every read through the given `exec`. */
  scan: (exec: Exec) => T;
  /** The store layer (`cachedExec`): answers a read it holds, else asks `inner`. */
  cache: (inner: Exec) => Exec;
  /** Runs git (and any read that is not `gh`) now; its answers are kept for the rest of the scan. */
  sync: Exec;
  async: ExecAsync;
  concurrency?: number;
  maxRounds?: number;
}

export interface RoundsResult<T> {
  result: T;
  /** Scan passes made. */
  rounds: number;
  /** `gh` reads that went to the network. */
  fetched: number;
}

/** Run `items` through `work`, at most `limit` at a time. */
async function pool<I>(items: readonly I[], limit: number, work: (item: I) => Promise<void>) {
  let next = 0;

  const worker = async () => {
    for (let i = next++; i < items.length; i = next++) await work(items[i]!);
  };

  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, worker));
}

export async function scanInRounds<T>(o: RoundsOptions<T>): Promise<RoundsResult<T>> {
  const answered = new Map<string, RunResult>();
  const memo = new Map<string, RunResult>();
  let missed = new Map<string, { cmd: string[]; cwd: string }>();
  let lookingUp = new Set<string>();
  let fetched = 0;

  const inner: Exec = (cmd, cwd) => {
    const key = `${cwd}\0${cmd.join(" ")}`;

    if (cmd[0] !== "gh") {
      const seen = memo.get(key);

      if (seen) return seen;
      const r = o.sync(cmd, cwd);
      memo.set(key, r);

      return r;
    }

    const known = answered.get(key);

    if (known) return known;

    // a search is only issued when its workspace's PR is not merged, which the PR read decides: wait for it
    if (isSearch(cmd) && lookingUp.has(cwd)) return PENDING;

    if (isPrLookup(cmd)) lookingUp.add(cwd);

    missed.set(key, { cmd, cwd });

    return PENDING;
  };

  const exec = o.cache(inner);
  const max = o.maxRounds ?? MAX_ROUNDS;

  for (let round = 1; ; round++) {
    missed = new Map();
    lookingUp = new Set();
    const result = o.scan(exec);

    if (missed.size === 0 || round >= max) return { result, rounds: round, fetched };

    fetched += missed.size;
    await pool([...missed], o.concurrency ?? READ_CONCURRENCY, async ([key, { cmd, cwd }]) => {
      answered.set(key, await o.async(cmd, cwd));
    });
  }
}
