/**
 * `overbridge diff-pane`: the tab's diff column. It is always the live diff viewer (inline, no file list: only the overlay goes side
 * by side), which follows what the agent edits and the turn the turns panel selects (`diff-view` file). Its own keys flip the
 * scope, mode and context in place: there is no pager to hand the screen to, so a flip never shows a prompt to dismiss.
 */
import { diffViewer } from "./diff-viewer-run";
import { FOLLOW_POLL_MS, PAGER_MIN_MS } from "./panes";

export async function diffPane(ws: string): Promise<void> {
  for (;;) {
    const startedMs = Date.now();

    await diffViewer(ws, true);

    // a viewer that could not run (no tty) returns at once: wait instead of spinning
    if (Date.now() - startedMs < PAGER_MIN_MS) await new Promise((r) => setTimeout(r, FOLLOW_POLL_MS));
  }
}
