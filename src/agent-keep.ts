import { agentDirOf, diffSideSpec } from "./layout";
import { defaultMux, type Mux, type MuxPane } from "./mux";
import { findPane, paneTitle } from "./panes";
import { selfCommand } from "./paths";
import { isIceboxed, type WorkspaceState } from "./state";

/** After opening a Claude pane, leave the multiplexer this long to list it before another is opened. */
export const REOPEN_COOLDOWN_MS = 10_000;

export interface AgentKeepDeps {
  mux?: Pick<Mux, "listPanes" | "newPane" | "closePane">;
  self?: string[];
  now?: () => number;
  cwd?: (ws: string) => string;
}

/** Whether a replacement Claude given a prompt starts a new conversation or continues the last one. */
export const Conversation = { Fresh: "fresh", Continue: "continue" } as const;

export type Conversation = (typeof Conversation)[keyof typeof Conversation];

const lastOpenedMs = new Map<string, number>();

export const resetAgentKeep = () => lastOpenedMs.clear();

/** Whether Claude's pane should be brought back in `w`'s tab: the workspace is live, the user did not end the session, and its tab is the one in view (opening a pane focuses it). */
export const shouldKeepAgent = (w: WorkspaceState | undefined, endedForGood: boolean, focused: boolean): boolean => w !== undefined && !w.removing && !isIceboxed(w) && !endedForGood && focused;

/** A failed multiplexer query lists no panes, so only a listed sidebar shows the tab's panes are really there. */
const hasSidebar = (panes: MuxPane[], ws: string) => panes.some((p) => p.tab === ws && p.title === "sidebar");

/** Where a replacement Claude opens: left of the diff (or terminal) pane, which hold the right-hand column, else under the top panel. */
export function placement(panes: MuxPane[], ws: string): { anchor: string; direction: "left" | "down" } | undefined {
  const beside = findPane(panes, ws, "diff") ?? findPane(panes, ws, "terminal");

  if (beside) return { anchor: beside.id, direction: "left" };
  const top = panes.find((p) => !p.exited && p.tab === ws && p.title === "top");

  return top ? { anchor: top.id, direction: "down" } : undefined;
}

/**
 * Bring Claude back into `ws`'s tab when its pane was closed or left behind exited. Does nothing unless the tab's
 * sidebar pane is listed, so a failed multiplexer query never opens panes. The caller decides when it is safe.
 * With `prompt` the new Claude starts on it: in a fresh conversation, or after the last one with `Conversation.Continue`.
 */
export function ensureAgentPane(ws: string, deps: AgentKeepDeps = {}, prompt?: string, conversation: Conversation = Conversation.Fresh): boolean {
  const mux = deps.mux ?? defaultMux();
  const now = (deps.now ?? Date.now)();
  const panes = mux.listPanes();

  if (!hasSidebar(panes, ws)) return false;

  if (findPane(panes, ws, "claude")) return false;

  if (now - (lastOpenedMs.get(ws) ?? -Infinity) < REOPEN_COOLDOWN_MS) return false;

  // a command pane that exited stays behind in tmux; clear it so the tab does not collect corpses
  panes.filter((p) => p.exited && p.tab === ws && p.title === paneTitle(ws, "claude")).forEach((p) => mux.closePane(p.id));

  const where = placement(panes, ws);

  if (!where) return false;
  // a refused open is not retried until the cooldown ends either, since opening focuses the anchor pane
  lastOpenedMs.set(ws, now);
  const self = deps.self ?? selfCommand();

  return mux.newPane({
    ...where,
    title: paneTitle(ws, "claude"),
    cwd: (deps.cwd ?? agentDirOf)(ws),
    // a pane that never came up has no conversation to continue, so it starts fresh on the prompt it lost
    command: prompt ? [...self, "claude", ws, "--", ...(conversation === Conversation.Continue ? ["--continue"] : []), "--", prompt] : [...self, "claude", ws, "--", "--continue"],
    closeOnExit: false,
  });
}

/** What `seedDiffPane` found: `Retry` while the tab's panes are not listed yet, else `Done`. */
export const DiffSeed = { Done: "done", Retry: "retry" } as const;

export type DiffSeed = (typeof DiffSeed)[keyof typeof DiffSeed];

export interface DiffSeedDeps {
  mux?: Pick<Mux, "listPanes" | "newPane" | "focusPane">;
  self?: string[];
}

/**
 * Open the diff column beside Claude, unframed, when the tab has none, then give Claude focus back. A refused open, or a
 * tab whose Claude has exited, is `Done` too, so the caller stops asking.
 */
export function seedDiffPane(ws: string, deps: DiffSeedDeps = {}): DiffSeed {
  const mux = deps.mux ?? defaultMux();
  const panes = mux.listPanes();

  if (!hasSidebar(panes, ws)) {
    return DiffSeed.Retry;
  }

  if (findPane(panes, ws, "diff")) {
    return DiffSeed.Done;
  }

  const claude = findPane(panes, ws, "claude");

  if (!claude) {
    return panes.some((p) => p.exited && p.tab === ws && p.title === paneTitle(ws, "claude")) ? DiffSeed.Done : DiffSeed.Retry;
  }

  const side = diffSideSpec(ws, deps.self ?? selfCommand());
  const opened = mux.newPane({ anchor: claude.id, direction: "right", title: side.name, cwd: side.cwd, command: side.command, closeOnExit: false });

  if (opened) {
    mux.focusPane(claude.id);
  }

  return DiffSeed.Done;
}
