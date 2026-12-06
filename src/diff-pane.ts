/**
 * `overbridge diff-pane`: the tab's diff column. The branch scope reads in `less` (scrollback, search; `q` reads git again), the turn scope
 * in the live diff viewer (inline, no file list: only the overlay goes side by side), which follows what the agent edits. `t` flips the scope in either, so it flips between the two.
 */
import { readPanel } from "./diff-panel";
import { diffViewer } from "./diff-viewer-run";
import { DEFAULT_VIEW, readDiffView, type DiffView } from "./diff-view";
import { diffPager, FOLLOW_POLL_MS, PAGER_MIN_MS, renderDiff, type FocusMode } from "./panes";
import { metaDir, selfCommand } from "./paths";
import { shellQuote } from "./util";

/** The renderer for `view`: `less` for the whole branch, the live viewer for a turn. */
export const rendererFor = (view: DiffView): "less" | "viewer" => (view.scope === "turn" ? "viewer" : "less");

export async function diffPane(ws: string): Promise<void> {
  const meta = metaDir();
  const self = selfCommand();
  const command = (...args: string[]) => [...self, "diff", "--ws", ws, ...args].map(shellQuote).join(" ");

  for (;;) {
    const view = readDiffView(meta, ws) ?? DEFAULT_VIEW;

    const startedMs = Date.now();

    // an open panel takes the column in every scope: the pager cannot show it
    if (rendererFor(view) === "viewer" || readPanel(meta, ws).open) {
      await diffViewer(ws, true);

      // a viewer that could not run (no tty) returns at once: wait instead of spinning
      if (Date.now() - startedMs < PAGER_MIN_MS) await new Promise((r) => setTimeout(r, FOLLOW_POLL_MS));

      continue;
    }

    const focus: FocusMode | undefined = view.mode === "focused" ? { keep: new Set(), relaxed: view.relaxed } : undefined;
    const out = renderDiff(ws, process.stdout.columns ?? 80, undefined, false, focus, view);

    if (out) {
      diffPager(out, { overlay: focus ? undefined : command("--overlay"), toggles: { scope: command("--toggle", "scope"), mode: command("--toggle", "mode"), context: command("--toggle", "context") } });
    } else {
      // nothing to page: the viewer shows the empty message and takes the same keys (t flips to the turn)
      await diffViewer(ws, true);
    }

    // a pager that was not shown (no less on PATH): look again later instead of spinning
    if (Date.now() - startedMs < PAGER_MIN_MS) await new Promise((r) => setTimeout(r, FOLLOW_POLL_MS));
  }
}
