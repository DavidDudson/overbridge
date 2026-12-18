import { parseRef } from "./pr-panel-actions";
import { readPrList } from "./prlist-data";
import { OverbridgeError } from "./util";
import { loadRootLayers } from "./project-config";
import { watchEffect, type WatchEffectInput } from "./watch-effect";
import { defaultWatchDeps, openPrRow, releaseWatchLock, runWatchTick, takeWatchLock, wakeWatched } from "./watch-run";

const USAGE = "usage: overbridge watch [ls|tick|rm <owner/repo#number>|toggle <owner/repo#number>|wake <owner/repo#number>]";

const refOf = (ref: string): { repo: string; number: number } => {
  const parsed = parseRef(ref);

  if (!parsed) {
    throw new OverbridgeError(`not a PR reference: ${ref}; pass owner/repo#number`);
  }

  return parsed;
};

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

/** `overbridge watch`: list watched PRs, run one tick, or stop watching one. */
export async function watchCommand(args: string[]): Promise<void> {
  const [sub = "ls", ...rest] = args;

  if (sub === "tick" && !rest.length) {
    const report = await runWatchTick();

    return console.log(JSON.stringify(report));
  }

  // internal: the Rust daemon's tick asks for what it has no port for (JSON in on stdin, JSON out on stdout)
  if (sub === "effect" && rest.length === 1) {
    return console.log(await effectReply(rest[0]!));
  }

  if (sub === "wake" && rest.length === 1) {
    return console.log(wake(rest[0]!));
  }

  throw new OverbridgeError(USAGE);
}
