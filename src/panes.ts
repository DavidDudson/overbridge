import { loadRepoConfig } from "./config-read";
import { defaultMux, type Mux, type MuxPane } from "./mux";
import { orchestrationTab } from "./orchestration";
import { findPane, paneTitle } from "./pane-title";
import { root, selfCommand, worktreePath, wsDir } from "./paths";
import { getWorkspace, readState } from "./state";
import type { PaneKind } from "./top";

/**
 * The claude / terminal / diff buttons. Claude is always open at the left of the tab; terminal and
 * diff open on demand in a column to its right, and a second press closes them. Panes are found by
 * the title the layout and this module give them, so nothing is stored.
 */

export { findPane, paneTitle };

/** Where a terminal opens: the first claimed repo's worktree, else the workspace dir. */
function terminalDir(ws: string): string {
  const repo = terminalRepo(ws);

  return repo ? worktreePath(ws, repo) : wsDir(ws);
}

const terminalRepo = (ws: string): string | undefined => Object.keys(getWorkspace(readState(), ws).repos)[0];

/** The terminal's command: the user's shell inside the repo's dev shell, or nothing (the multiplexer's default shell). */
function terminalCommand(ws: string, deps: PaneDeps): string[] {
  const repo = terminalRepo(ws);

  if (!repo) return [];

  try {
    if (!loadRepoConfig(worktreePath(ws, repo), repo).shell) return [];
  } catch {
    return [];
  }

  return [...deps.self, "shell", repo, "--ws", ws, "--", process.env.SHELL || "sh"];
}

export interface PaneDeps {
  mux: Mux;
  self: string[];
}

const defaultDeps = (): PaneDeps => ({ mux: defaultMux(), self: selfCommand() });

/**
 * Press of a pane button. Claude: focus it. Terminal / diff: close it if open, else open it to the
 * right of claude, or below the other right-hand pane when one is already there.
 */
export function togglePane(ws: string, kind: PaneKind, deps: PaneDeps = defaultDeps()): string | undefined {
  const { mux } = deps;
  const panes = mux.listPanes();
  const claude = findPane(panes, ws, "claude");

  if (kind === "claude") {
    if (!claude) return "no claude pane in this tab";
    mux.focusPane(claude.id);

    return undefined;
  }

  if (kind === "diff") return toggleDiffOverlay(ws, panes, claude, deps);

  const open = findPane(panes, ws, kind);

  if (open) {
    mux.closePane(open.id);

    if (claude) mux.focusPane(claude.id);

    return undefined;
  }

  const other = findPane(panes, ws, "diff");
  const anchor = other ?? claude;

  if (!anchor) return "no claude pane in this tab";

  const opened = mux.newPane({
    anchor: anchor.id,
    direction: other ? "down" : "right",
    title: paneTitle(ws, kind),
    cwd: terminalDir(ws),
    command: terminalCommand(ws, deps),
    closeOnExit: false,
  });

  return opened ? undefined : `could not open ${kind}`;
}

/** Title of the diff viewer overlay, which the diff button and the pager's `d` open. */
const overlayTitle = (ws: string) => `${paneTitle(ws, "diff")} (viewer)`;

/** The diff button: close the viewer overlay when it is open, else open it over the tab; the tab's own diff column is left alone. */
function toggleDiffOverlay(ws: string, panes: MuxPane[], claude: MuxPane | undefined, deps: PaneDeps): string | undefined {
  const open = panes.find((p) => !p.exited && p.tab === ws && p.title === overlayTitle(ws));

  if (open) {
    deps.mux.closePane(open.id);

    if (claude) deps.mux.focusPane(claude.id);

    return undefined;
  }

  return openDiffOverlay(ws, deps);
}

/**
 * Focus the Claude pane of `tab`'s tab; false when the tab has none (then focus stays where the multiplexer put it).
 * Takes a `Mux` so `overbridge go` can reach the session from outside it.
 */
/** Whether `ws` has a tab with its agent pane open; true outside a session, where panes cannot be read. */
export function hasAgentPane(ws: string, mux: Mux): boolean {
  return !mux.inSession() || (mux.tabs().includes(ws) && findPane(mux.listPanes(), ws, "claude") !== undefined);
}

export function focusClaude(tab: string, mux: Mux): boolean {
  const claude = findPane(mux.listPanes(), tab, "claude");

  return claude !== undefined && mux.focusPane(claude.id);
}

/** Open the diff viewer (`overbridge diff viewer`: a file list beside the scrolling side-by-side diff) as an overlay on the current tab. */
export function openDiffOverlay(ws: string, deps: PaneDeps = defaultDeps()): string | undefined {
  const opened = deps.mux.newPane({
    anchor: deps.mux.ownPaneId() ?? findPane(deps.mux.listPanes(), ws, "claude")?.id ?? "",
    direction: "right",
    title: overlayTitle(ws),
    cwd: terminalDir(ws),
    command: [...deps.self, "diff", "viewer", "--ws", ws],
    closeOnExit: true,
    floating: true,
  });

  return opened ? undefined : "could not open the diff viewer";
}

/** Opens the artifacts viewer over the tab: `ws`'s artifacts, or every workspace's when `ws` is an orchestration tab (it has none of its own). */
export function openArtifactsOverlay(ws: string, deps: PaneDeps = defaultDeps()): string | undefined {
  const orchestration = orchestrationTab(ws) !== undefined;

  const opened = deps.mux.newPane({
    anchor: deps.mux.ownPaneId() ?? findPane(deps.mux.listPanes(), ws, "claude")?.id ?? "",
    direction: "right",
    title: `${ws} · artifacts`,
    cwd: orchestration ? root() : terminalDir(ws),
    command: [...deps.self, "artifacts", "viewer", ...(orchestration ? ["--all"] : ["--ws", ws])],
    closeOnExit: true,
    floating: true,
  });

  return opened ? undefined : "could not open the artifacts viewer";
}
