import { parseRef } from "./pr-panel-actions";
import { readPrList } from "./prlist-data";
import { readState, withState } from "./state";
import { OverbridgeError } from "./util";
import { toggleWatch, unwatch } from "./watch";
import { defaultWatchDeps, runWatchTick, wakeWatched } from "./watch-run";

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

    return `${key}  ${e.ws} (${live}) ${e.branch}  noticed ${e.noticedAt}${fired}${paused}`;
  });

  return rows.length ? rows.join("\n") : "no watched PRs";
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

  if (sub === "rm" && rest.length === 1) {
    const key = rest[0]!;

    const found = withState((s) => {
      const had = unwatch(s, key);

      // without the opt-out, the next tick would watch the same finished workspace again
      if (had) s.unwatched = [...new Set([...(s.unwatched ?? []), key])];

      return had;
    });

    if (!found) throw new OverbridgeError(`${key} is not watched; \`overbridge watch ls\` lists the watched PRs`);

    return console.log(`stopped watching ${key}`);
  }

  if (sub === "toggle" && rest.length === 1) {
    const { repo, number } = refOf(rest[0]!);

    return console.log(withState((s) => toggleWatch(s, repo, number, new Date().toISOString())));
  }

  if (sub === "wake" && rest.length === 1) {
    const { repo, number } = refOf(rest[0]!);
    const row = readPrList("prs").rows.find((r) => r.repo.toLowerCase() === repo.toLowerCase() && r.number === number);

    try {
      return console.log(wakeWatched(defaultWatchDeps(), repo, number, row));
    } catch (e) {
      throw new OverbridgeError(e instanceof Error ? e.message : String(e));
    }
  }

  throw new OverbridgeError(USAGE);
}
