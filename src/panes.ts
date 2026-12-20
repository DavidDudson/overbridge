import { defaultMux, type Mux } from "./mux";
import { findPane, paneTitle } from "./pane-title";
import { selfCommand, worktreePath, wsDir } from "./paths";
import { getWorkspace, readState } from "./state";

/**
 * Panes found by the title the layout gives them, and the overlays that open over a tab. The claude / terminal / diff
 * buttons are the `layout-pane` action, which obd runs.
 */

export { findPane, paneTitle };

/** Where a terminal opens: the first claimed repo's worktree, else the workspace dir. */
function terminalDir(ws: string): string {
  const repo = terminalRepo(ws);

  return repo ? worktreePath(ws, repo) : wsDir(ws);
}

const terminalRepo = (ws: string): string | undefined => Object.keys(getWorkspace(readState(), ws).repos)[0];

export interface PaneDeps {
  mux: Mux;
  self: string[];
}

const defaultDeps = (): PaneDeps => ({ mux: defaultMux(), self: selfCommand() });

/** Title of the diff viewer overlay, which the diff button and the pager's `d` open. */
const overlayTitle = (ws: string) => `${paneTitle(ws, "diff")} (viewer)`;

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

