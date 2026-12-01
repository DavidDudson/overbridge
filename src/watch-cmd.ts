import { readState, withState } from "./state";
import { OverbridgeError } from "./util";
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
      if (!s.watching?.[key]) {
        return false;
      }

      const { [key]: _gone, ...others } = s.watching;
      s.watching = others;

      return true;
    });

    if (!found) throw new OverbridgeError(`${key} is not watched; \`overbridge watch ls\` lists the watched PRs`);

    return console.log(`stopped watching ${key}`);
  }

  throw new OverbridgeError(USAGE);
}
