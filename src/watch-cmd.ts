import { readState, withState } from "./state";
import { OverbridgeError } from "./util";
import { unwatch } from "./watch";
import { runWatchTick } from "./watch-run";

const USAGE = "usage: overbridge watch [ls|tick|rm <owner/repo#number>]";

/** One line per watched PR: key, workspace (and whether it is live), and the last trigger. */
export function watchList(): string {
  const state = readState();

  const rows = Object.entries(state.watching ?? {}).map(([key, e]) => {
    const live = state.workspaces[e.ws] ? "live" : "removed";
    const fired = e.firedAt ? `  last: ${e.firedFor ?? "trigger"} at ${e.firedAt}` : "";

    return `${key}  ${e.ws} (${live}) ${e.branch}  noticed ${e.noticedAt}${fired}`;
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

  throw new OverbridgeError(USAGE);
}
