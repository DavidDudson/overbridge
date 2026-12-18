import { Action, Keyset, moveSelection, resolve as resolveKey } from "./keys";
import { createPanePainter, guardPane } from "./pane-paint";
import { onResize } from "./frame-budget";
import { existsSync } from "node:fs";
import { killApp, recordIds, stopApp } from "./apps";
import { spawnAsync } from "./child";
import { getRepo } from "./config";
import { appsToStop, closeExplorePanes, exploreDir, exploreRepos, LIST_POLL_MS, openPanelRepo, pickerHit, type PickerView, readSelected, renderPicker, showPanel, showTerminal, singleFlight, SYNC_MS, type TerminalDeps, toggleTerminal, writeSelected } from "./explore";
import * as git from "./git";
import { defaultMux } from "./mux";
import { obBinary } from "./ob-child";
import { EXPLORE_TAB } from "./orchestration";
import { selfCommand } from "./paths";
import { loadRepoConfig } from "./project-config";
import { shellInvocation } from "./shell";
import { decodeInput, ENTER_SCREEN, frame, LEAVE_SCREEN } from "./term";
import { type PanelOptions, topPanel } from "./top-run";
import { errorMessage, exec } from "./util";
import { isFocused, readView } from "./mux-view";

/** `overbridge explore shell <repo>`: the user's shell in the explore checkout, inside the repo's dev shell when it has one. */
export function exploreShell(repo: string) {
  const dir = exploreDir(repo);
  let spec;

  try {
    spec = loadRepoConfig(dir, repo).shell;
  } catch (e) {
    process.stderr.write(`overbridge explore: ${repo}'s config did not load (${errorMessage(e)}); starting a shell without its dev shell\n`);
    spec = undefined;
  }

  const inv = shellInvocation(repo, dir, spec, [process.env.SHELL || "sh"]);
  process.exit(exec(inv.cmd, { cwd: inv.cwd, env: inv.env }));
}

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

/** Stop every explore app of `repo`, so a repo you have left holds no pool port. Returns what failed, for the panel. */
function stopExploreApps(repo: string): string | undefined {
  const dir = exploreDir(repo);
  let specs;

  try {
    specs = loadRepoConfig(dir, repo).apps;
  } catch (e) {
    for (const id of recordIds(EXPLORE_TAB, repo)) killApp(EXPLORE_TAB, repo, id);

    return `${repo}'s config did not load (${errorMessage(e)}), so its apps were killed without their stop commands`;
  }

  const configured = new Set(specs.map((spec) => spec.id));

  const failed = specs.flatMap((spec) => {
    try {
      stopApp(EXPLORE_TAB, repo, spec, dir);

      return [];
    } catch (e) {
      return [`${spec.id} (${errorMessage(e)})`];
    }
  });

  // a sync can drop an app from the config while it runs; its record still names the process to stop
  for (const id of recordIds(EXPLORE_TAB, repo).filter((id) => !configured.has(id))) killApp(EXPLORE_TAB, repo, id);

  return failed.length ? `could not stop ${repo}'s ${failed.join(", ")}` : undefined;
}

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

/** The picker's frame for the list's current state. */
function pickerView(state: { repos: string[]; selected: number; open: string | undefined; message: string | undefined }, width: number, height: number): PickerView {
  const { repos, selected, open, message } = state;
  const checkedOut = new Set(repos.filter((r) => existsSync(exploreDir(r))));
  const view: PickerView = { repos, selected, checkedOut, width, height };

  if (open !== undefined) view.open = open;

  if (message) view.message = message;

  return view;
}

function quitExplore(deps: TerminalDeps): never {
  closeExplorePanes(deps);
  process.stdout.write(LEAVE_SCREEN);
  process.exit(0);
}

/** The repo list on the left of the @explore tab: Enter or a click opens that repo's panel beside it. */
export async function exploreList() {
  guardPane("explore");

  if (!process.stdin.isTTY) throw new Error("overbridge explore needs a terminal");
  const deps: TerminalDeps = { mux: defaultMux(), self: selfCommand() };
  const repos = exploreRepos();
  const last = readSelected();
  let selected = Math.max(0, last ? repos.indexOf(last) : 0);
  let message: string | undefined;
  let open = openPanelRepo(deps.mux.listPanes());
  let choosing = false;
  /** The newest repo asked for while a checkout ran; opened once it ends. */
  let queued: string | undefined;
  const painter = createPanePainter();
  const height = () => process.stdout.rows ?? 24;

  const draw = () => {
    const width = process.stdout.columns ?? 80;

    painter.paint(frame(renderPicker(pickerView({ repos, selected, open, message }, width, height())), height(), width));
  };

  const refreshOpen = () => {
    open = openPanelRepo(deps.mux.listPanes());
    draw();
  };

  const choose = async (repo: string) => {
    if (choosing) {
      queued = repo;
      message = `${repo} opens once the checkout ends`;

      return;
    }

    choosing = true;

    try {
      message = await openRepo(repo, deps, (busy) => {
        message = busy;
        draw();
      });
    } finally {
      choosing = false;
      refreshOpen();
    }

    const next = queued;
    queued = undefined;

    if (next !== undefined) {
      await choose(next);
    }
  };

  process.stdout.write(ENTER_SCREEN);
  process.stdin.setRawMode?.(true);
  process.stdin.resume();
  process.stdin.on("data", (data) => {
    for (const input of decodeInput(data.toString())) {
      // a checkout's progress line stays until it ends
      if (!choosing) {
        message = undefined;
      }

      if (input.kind === "click") {
        const hit = pickerHit(input.row, repos, selected, height());

        if (hit !== undefined) {
          selected = repos.indexOf(hit);
          void choose(hit);
        }

        continue;
      }

      const current = repos[selected];
      const action = resolveKey(Keyset.explore, input.key);

      if (action === Action.Quit) quitExplore(deps);
      else if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) selected = moveSelection(action, selected, repos.length);
      else if ((action === Action.Enter || input.key === " ") && current !== undefined) void choose(current);
    }

    draw();
  });
  onResize(process.stdout, draw, () => painter.invalidate());

  // the open marker follows a panel closed with q
  setInterval(() => {
    if (isFocused(EXPLORE_TAB, readView())) refreshOpen();
  }, LIST_POLL_MS);

  draw();

  if (last !== undefined && existsSync(exploreDir(last))) await choose(last);

  // q exits the process; until then the list stays, since the CLI exits once this resolves
  await new Promise<never>(() => {});
}

/**
 * Check `repo` out if it has no checkout yet, stop the last repo's apps, and show its panel. `progress` gets a line to
 * show while the checkout runs. Resolves to a message for the list, or undefined.
 */
async function openRepo(repo: string, deps: TerminalDeps, progress: (line: string) => void): Promise<string | undefined> {
  let message: string | undefined;

  if (openPanelRepo(deps.mux.listPanes()) === repo && existsSync(exploreDir(repo))) {
    // an open panel does not restart, so its startup sync does not run; a pick still brings the checkout up to date
    return (await sync(repo)) || undefined;
  }

  if (!existsSync(exploreDir(repo))) {
    progress(`checking out ${repo} on ${git.defaultBranch(getRepo(repo))}…`);

    const note = await sync(repo);

    if (!existsSync(exploreDir(repo))) {
      return note || `could not check out ${repo}`;
    }

    message = note || undefined;
  }

  const stop = appsToStop(readSelected(), repo);

  if (stop !== undefined) {
    message = stopExploreApps(stop) ?? message;
  }

  writeSelected(repo);

  return showPanel(repo, deps) ?? message;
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
