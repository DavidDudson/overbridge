import { Action, Keyset, moveSelection, resolve as resolveKey } from "./keys";
import { existsSync } from "node:fs";
import { killApp, recordIds, stopApp } from "./apps";
import { spawnAsync } from "./child";
import { getRepo } from "./config";
import { exploreDir, exploreRepos, LIST_POLL_MS, openPanelRepo, pickerHit, type PickerView, readSelected, renderPicker, showPanel, showTerminal, singleFlight, SYNC_MS, type TerminalDeps, toggleTerminal, writeSelected } from "./explore";
import * as git from "./git";
import { defaultMux } from "./mux";
import { EXPLORE_TAB } from "./orchestration";
import { selfCommand } from "./paths";
import { loadRepoConfig } from "./project-config";
import { shellInvocation } from "./shell";
import { decodeInput, ENTER_SCREEN, frame, LEAVE_SCREEN } from "./term";
import { type PanelOptions, topPanel } from "./top-run";
import { errorMessage, exec } from "./util";
import { createPainter, isFocused, readView } from "./mux-view";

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
    const r = await spawnAsync([...selfCommand(), "explore", "sync", repo]);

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

/** The repo list on the left of the @explore tab: Enter or a click opens that repo's panel beside it. */
export async function explorePane() {
  if (!process.stdin.isTTY) throw new Error("overbridge explore needs a terminal");
  const deps: TerminalDeps = { mux: defaultMux(), self: selfCommand() };
  const repos = exploreRepos();
  const last = readSelected();
  let selected = Math.max(0, last ? repos.indexOf(last) : 0);
  let message: string | undefined;
  let choosing = false;
  const painter = createPainter((text) => process.stdout.write(text));
  const height = () => process.stdout.rows ?? 24;

  const draw = () => {
    const width = process.stdout.columns ?? 80;
    const checkedOut = new Set(repos.filter((r) => existsSync(exploreDir(r))));
    const view: PickerView = { repos, selected, checkedOut, width, height: height() };
    const open = openPanelRepo(deps.mux.listPanes());

    if (open !== undefined) view.open = open;

    if (message) view.message = message;
    painter.paint(frame(renderPicker(view), height(), width));
  };

  /** Check `repo` out if it has no checkout yet, stop the last repo's apps, and show its panel. */
  const choose = async (repo: string) => {
    if (choosing) return;
    choosing = true;

    try {
      if (!existsSync(exploreDir(repo))) {
        message = `checking out ${repo} on ${git.defaultBranch(getRepo(repo))}…`;
        draw();

        const note = await sync(repo);

        if (!existsSync(exploreDir(repo))) {
          message = note || `could not check out ${repo}`;

          return;
        }

        message = note || undefined;
      }

      const previous = readSelected();

      if (previous !== undefined && previous !== repo) message = stopExploreApps(previous) ?? message;
      writeSelected(repo);
      message = showPanel(repo, deps) ?? message;
    } finally {
      choosing = false;
      draw();
    }
  };

  process.stdout.write(ENTER_SCREEN);
  process.stdin.setRawMode?.(true);
  process.stdin.resume();
  process.stdin.on("data", (data) => {
    for (const input of decodeInput(data.toString())) {
      message = undefined;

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

      if (action === Action.Quit) {
        process.stdout.write(LEAVE_SCREEN);
        process.exit(0);
      } else if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) selected = moveSelection(action, selected, repos.length);
      else if ((action === Action.Enter || input.key === " ") && current !== undefined) void choose(current);
    }

    draw();
  });
  process.stdout.on("resize", () => {
    painter.invalidate();
    draw();
  });

  // the open marker follows a panel closed with q; the painter writes only when the frame changed
  setInterval(() => {
    if (isFocused(EXPLORE_TAB, readView())) draw();
  }, LIST_POLL_MS);

  draw();

  if (last !== undefined && existsSync(exploreDir(last))) await choose(last);
}

/** `overbridge explore panel <repo>`: the top panel over `repo`'s checkout, beside the list, with its terminal below. */
export async function explorePanel(repo: string) {
  if (!process.stdin.isTTY) throw new Error("overbridge explore panel needs a terminal");
  const deps: TerminalDeps = { mux: defaultMux(), self: selfCommand() };
  const sink = messageSink();
  const message = showTerminal(repo, deps);

  void sync(repo).then(sink.report);

  const timer = setInterval(() => {
    if (isFocused(EXPLORE_TAB, readView())) void sync(repo).then(sink.report);
  }, SYNC_MS);

  const panel: PanelOptions = {
    name: EXPLORE_TAB,
    scope: { dir: exploreDir(repo), repos: [{ repo, dir: exploreDir(repo), claim: { branch: git.defaultBranch(getRepo(repo)) } }], panes: ["terminal"] },
    pane: () => toggleTerminal(repo, deps),
    onMessage: sink.bind,
  };

  if (message) panel.message = message;

  try {
    await topPanel(undefined, panel);
  } finally {
    clearInterval(timer);
  }

  process.exit(0);
}
