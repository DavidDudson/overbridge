import { parseRef } from "./pr-panel-actions";
import { readPrList } from "./prlist-data";
import { readState, withState } from "./state";
import { OverbridgeError } from "./util";
import { toggleWatch, unwatch } from "./watch";
import { loadRootLayers } from "./project-config";
import { readFileSync } from "node:fs";
import { watchEffect, type WatchEffectInput } from "./watch-effect";
import { defaultWatchDeps, openPrRow, releaseWatchLock, runWatchTick, takeWatchLock, wakeWatched, watchStatusPath, type WatchStatus } from "./watch-run";

/** The last tick's gaps, or undefined before one ran. */
function readWatchStatus(): WatchStatus | undefined {
  try {
    // SAFETY: the file is only written by `writeStatus` in watch-run.ts, which writes a WatchStatus; a hand edit shows odd text at worst
    return JSON.parse(readFileSync(watchStatusPath(), "utf8")) as WatchStatus;
  } catch {
    return undefined;
  }
}

const USAGE = "usage: overbridge watch [ls|tick|rm <owner/repo#number>|toggle <owner/repo#number>|wake <owner/repo#number>]";

const refOf = (ref: string): { repo: string; number: number } => {
  const parsed = parseRef(ref);

  if (!parsed) {
    throw new OverbridgeError(`not a PR reference: ${ref}; pass owner/repo#number`);
  }

  return parsed;
};

/** One line per watched PR: key, workspace (and whether it is live), and the last trigger. */
export function watchList(): string {
  const state = readState();

  const rows = Object.entries(state.watching ?? {}).map(([key, e]) => {
    const live = state.workspaces[e.ws] ? "live" : "removed";
    const fired = e.firedAt ? `  last: ${e.firedFor ?? "trigger"} at ${e.firedAt}` : "";
    const paused = e.paused ? `  paused ${e.paused}` : "";
    const failing = e.failure ? `  FAILING since ${e.failedAt ?? "?"}: ${e.failure}` : "";

    return `${key}  ${e.ws} (${live}) ${e.branch}  noticed ${e.noticedAt}${fired}${paused}${failing}`;
  });

  const gaps = readWatchStatus();
  const missing = (gaps?.notWatched ?? []).map((n) => `NOT WATCHED  ${n.key}: ${n.reason}`);
  const stale = gaps?.error ? [`WATCH BLIND  ${gaps.error} (as of ${gaps.at})`] : [];

  const stuck = Object.entries(state.nudges ?? {}).flatMap(([key, n]) => (n.flagged ? [`STUCK  ${key}: the same needs after ${n.count} nudges (since ${n.flagged}); the watch stopped nudging it`] : []));
  const dupes = (gaps?.duplicates ?? []).map((d) => `DUPLICATE  ${d.ws} repeats ${d.of}`);

  return [...(rows.length ? rows : ["no watched PRs"]), ...stuck, ...dupes, ...stale, ...missing].join("\n");
}

/** `overbridge watch wake`: the PR must be open on the @prs list, the watch on, and no tick running, so a task is never sent twice. */
function wake(ref: string): string {
  const { repo, number } = refOf(ref);

  if (!loadRootLayers().watch.enabled) {
    throw new OverbridgeError("the watch is off (watch.enabled: false in the root config.yml)");
  }

  const row = openPrRow(readPrList("prs").rows, repo, number);

  if (!row) {
    throw new OverbridgeError(`${ref} is not open on the @prs list; refresh it with r first`);
  }

  if (!takeWatchLock(process.pid)) {
    throw new OverbridgeError("a watch tick is running; wake it again in a minute");
  }

  try {
    return wakeWatched(defaultWatchDeps(), repo, number, row);
  } catch (e) {
    throw new OverbridgeError(e instanceof Error ? e.message : String(e));
  } finally {
    releaseWatchLock(process.pid);
  }
}

/** The JSON reply of `watch effect <name>`: the effect's value, or its error. */
async function effectReply(name: string): Promise<string> {
  const text = await Bun.stdin.text();

  try {
    // SAFETY: the Rust caller writes a JSON object; anything else fails in the effect and prints as an error
    const input = (text.trim() ? JSON.parse(text) : {}) as WatchEffectInput;

    return JSON.stringify({ ok: true, value: (await watchEffect(name, input)) ?? null });
  } catch (e) {
    return JSON.stringify({ ok: false, error: e instanceof Error ? e.message : String(e) });
  }
}

function stopWatching(key: string): string {
  const found = withState((s) => {
    const had = unwatch(s, key);

    // without the opt-out, the next tick would watch the same finished workspace again
    if (had) s.unwatched = [...new Set([...(s.unwatched ?? []), key])];

    return had;
  });

  if (!found) throw new OverbridgeError(`${key} is not watched; \`overbridge watch ls\` lists the watched PRs`);

  return `stopped watching ${key}`;
}

/** `overbridge watch`: list watched PRs, run one tick, or stop watching one. */
export async function watchCommand(args: string[]): Promise<void> {
  const [sub = "ls", ...rest] = args;

  if (sub === "ls" && !rest.length) {
    return console.log(watchList());
  }

  if (sub === "tick" && !rest.length) {
    const report = await runWatchTick();

    return console.log(JSON.stringify(report));
  }

  // internal: the Rust daemon's tick asks for what it has no port for (JSON in on stdin, JSON out on stdout)
  if (sub === "effect" && rest.length === 1) {
    return console.log(await effectReply(rest[0]!));
  }

  if (sub === "rm" && rest.length === 1) {
    return console.log(stopWatching(rest[0]!));
  }

  if (sub === "toggle" && rest.length === 1) {
    const { repo, number } = refOf(rest[0]!);

    return console.log(withState((s) => toggleWatch(s, repo, number, new Date().toISOString())));
  }

  if (sub === "wake" && rest.length === 1) {
    return console.log(wake(rest[0]!));
  }

  throw new OverbridgeError(USAGE);
}
