import { spawnAsync } from "./child";
import { getRepo } from "./config";
import { exploreDir, singleFlight, SYNC_MS, type TerminalDeps, showTerminal, toggleTerminal } from "./explore";
import * as git from "./git";
import { defaultMux } from "./mux";
import { obBinary } from "./ob-child";
import { EXPLORE_TAB } from "./orchestration";
import { selfCommand } from "./paths";
import { LEAVE_SCREEN } from "./term";
import { type PanelOptions, topPanel } from "./top-run";
import { errorMessage } from "./util";
import { isFocused, readView } from "./mux-view";

async function runSync(repo: string): Promise<string> {
  try {
    const r = await spawnAsync([obBinary("overbridge explore sync"), "explore", "sync", repo]);

    return r.code === 0 ? r.stderr.trim() : `sync failed: ${r.stderr.trim() || `exit ${r.code}`}`;
  } catch (e) {
    return `sync failed: ${errorMessage(e)}`;
  }
}

/**
 * Runs `overbridge explore sync <repo>` as a child so the pane keeps drawing; resolves to a message, empty on success.
 * A sync already running for `repo` is joined, so two never fetch or check out the same worktree at once.
 */
const sync = singleFlight(runSync);

/**
 * A message row a background sync can report to before the panel has opened: what arrives early is held and shown
 * once the panel hands over its `show`.
 */
function messageSink() {
  let show: ((message: string) => void) | undefined;
  let held: string | undefined;

  return {
    report: (message: string) => {
      if (!message) return;

      if (show) show(message);
      else held = message;
    },
    bind: (next: (message: string) => void) => {
      show = next;

      if (held) next(held);
      held = undefined;
    },
  };
}

/** `overbridge explore panel <repo>`: the top panel over `repo`'s checkout, beside the list, with its terminal below. */
export async function explorePanel(repo: string) {
  if (!process.stdin.isTTY) throw new Error("overbridge explore panel needs a terminal");
  let timer: ReturnType<typeof setInterval> | undefined;

  try {
    const deps: TerminalDeps = { mux: defaultMux(), self: selfCommand() };
    const branch = git.defaultBranch(getRepo(repo));
    const sink = messageSink();
    const message = showTerminal(repo, deps);

    void sync(repo).then(sink.report);

    timer = setInterval(() => {
      if (isFocused(EXPLORE_TAB, readView())) void sync(repo).then(sink.report);
    }, SYNC_MS);

    const panel: PanelOptions = {
      name: EXPLORE_TAB,
      scope: { dir: exploreDir(repo), repos: [{ repo, dir: exploreDir(repo), claim: { branch } }], panes: ["terminal"] },
      pane: () => toggleTerminal(repo, deps),
      onMessage: sink.bind,
    };

    if (message) {
      panel.message = message;
    }

    await topPanel(undefined, panel);
  } catch (e) {
    await holdError(`overbridge explore panel: ${repo}'s panel stopped: ${errorMessage(e)}`);
    process.exit(1);
  } finally {
    clearInterval(timer);
  }

  process.exit(0);
}

/** Show `text` until a key is pressed, so a pane that closes on exit does not vanish before its error is read. */
function holdError(text: string): Promise<void> {
  process.stdout.write(`${LEAVE_SCREEN}${text}\npress a key to close\n`);
  process.stdin.setRawMode?.(true);
  process.stdin.resume();

  return new Promise((resolve) => process.stdin.once("data", () => resolve()));
}
