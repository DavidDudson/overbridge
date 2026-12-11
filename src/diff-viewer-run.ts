/**
 * `overbridge diff-viewer`: the tty loop of the diff overlay. A file list in the left quarter, the whole diff side by side on
 * the right (scroll it with j/k, the wheel, page keys); choosing a file in the list only jumps the diff to it. In the tab's
 * diff column (`pane`) it has no list and shows the diff inline, since the column is too narrow to split. `v` flips
 * focused/full, `c` relaxes the context, `t` flips branch/turn, `s` shows the summary, `q` closes.
 * A button can open the targeted panel (`diff-panel.ts`) over all of that: one edit's hunk or one turn's change set, which
 * takes the screen until Esc, a second click or `PANEL_IDLE_MS` with no key. The diff it covers is kept as it was.
 */
import { DEFAULT_VIEW, headerLine, readDiffView, sameView, toggled, writeDiffView, type DiffView } from "./diff-view";
import { buildDoc, focusedSummary, loadFiles, type Doc, type LoadedFile } from "./diff-viewer-data";
import { readFocus } from "./diff-focus";
import { CLOSED, panelStep, readPanel, updatePanel, type PanelState } from "./diff-panel";
import { loadPanel, type PanelDoc } from "./diff-panel-data";
import { clipAnsi, decodeViewerInput, footer, jump, listRow, listTopFor, paintSelection, plainCols, selectedCols, step, summaryLines, ViewerLayout, widths, type Selection, type ViewerState } from "./diff-viewer";
import { emptyMessage } from "./panes";
import { metaDir } from "./paths";
import { join } from "node:path";
import { bold, copySequence, dim, ENTER_SCREEN, FRAME_END, FRAME_START, LEAVE_SCREEN } from "./term";

const red = (s: string) => `\x1b[31m${s}\x1b[0m`;

const ESC = "\x1b";

const PANEL_FOOTER = " ↑↓ file  j/k wheel scroll  Esc or the button again closes  (closes itself after 30 s idle)";

/** The panel's header row: what it shows and how much, or why it shows nothing. */
function panelHead(doc: PanelDoc | undefined, files: readonly LoadedFile[], failed: readonly string[]): string {
  const title = bold(`panel · ${doc?.title ?? ""}`);

  if (failed.length) return `${title} ${red(`· ${failed[0]}`)}`;

  const added = files.reduce((n, f) => n + f.entry.added, 0);
  const removed = files.reduce((n, f) => n + f.entry.removed, 0);

  return `${title}${dim(` · ${files.length} file${files.length === 1 ? "" : "s"} +${added} −${removed}`)}`;
}

/** How often the viewer looks at the diff-focus file. */
const FOCUS_POLL_MS = 500;

/** `pane`: the tab's own diff column, which never closes: `q` reads git again instead. */
export function diffViewer(ws: string, pane = false): Promise<void> {
  // no terminal to draw on or read keys from: return so the caller can back off
  if (!process.stdin.isTTY || !process.stdout.isTTY) return Promise.resolve();

  return new Promise((resolve) => {
    const layout = pane ? ViewerLayout.Inline : ViewerLayout.Split;
    let view: DiffView = readDiffView(metaDir(), ws) ?? DEFAULT_VIEW;
    let files: LoadedFile[] = [];
    let doc: Doc = { lines: [], starts: [] };
    let summary: string[] = [];
    let failed: string[] = [];
    let state: ViewerState = { sel: 0, top: 0, listTop: 0, summary: false };
    let last = "";
    let seenSeq = readFocus(metaDir(), ws)?.seq ?? 0;
    /** Which of the focus file's recent paths the diff shows: 0 is the newest. */
    let recentAt = 0;
    let timer: ReturnType<typeof setInterval> | undefined;
    /** The panel as the viewer last applied it; `lastInputAt` is the viewer's own clock, so a key costs no write. */
    let panel: PanelState = CLOSED;
    /** The diff the panel covers, kept while it is open and put back on close. */
    let saved: { files: LoadedFile[]; failed: string[]; doc: Doc; summary: string[]; state: ViewerState } | undefined;
    let panelDoc: PanelDoc | undefined;
    /** The mouse selection in screen cells, kept (inverted) until the next input; `dragging` while the button is down. */
    let selection: Selection | undefined;
    let dragging = false;
    /** The right column's text as last drawn, row by row: what a selection copies. */
    let drawn: string[] = [];
    /** What the last copy did, shown in the footer until the next input. */
    let note = "";

    const size = () => ({ cols: process.stdout.columns ?? 80, rows: process.stdout.rows ?? 24 });

    /** Read git again and rebuild the lines; the chosen file stays chosen when it is still there. */
    const reload = () => {
      const { right } = widths(size().cols, layout);

      selection = undefined;
      dragging = false;

      if (saved) return loadPanelDoc();

      const chosen = files[state.sel]?.entry.label;

      ({ files, failed } = loadFiles(ws, view));
      doc = buildDoc(files, view, right, layout);
      summary = summaryLines(files.map((f) => f.entry), view, focusedSummary(files));

      const sel = Math.max(0, files.findIndex((f) => f.entry.label === chosen));
      const body = Math.max(1, size().rows - 2);
      const top = Math.min(doc.starts[sel] ?? 0, Math.max(0, doc.lines.length - body));

      state = { sel, top: state.summary ? 0 : top, listTop: listTopFor(sel, 0, body, files.length), summary: state.summary };
    };

    /** Read the panel's target again and lay it out: focused whatever the view says, since an edit's hunk has no full-file form. */
    const loadPanelDoc = () => {
      if (!panel.open) return;

      const { right } = widths(size().cols, layout);

      panelDoc = loadPanel(ws, panel.target);
      ({ files, failed } = panelDoc);
      doc = buildDoc(files, { ...view, mode: "focused" }, right, layout);
      summary = [];
      state = { sel: 0, top: 0, listTop: 0, summary: false };
    };

    /** The panel opened (or moved to another target): keep what is shown and show it. */
    const enterPanel = (next: PanelState) => {
      if (!saved) saved = { files, failed, doc, summary, state };

      panel = next.open ? { ...next, lastInputAt: Date.now() } : next;
      loadPanelDoc();
      last = "";
    };

    /** The panel closed: the covered diff comes back as it was. True when the viewer quit. */
    const leavePanel = (): boolean => {
      const covered = saved;

      saved = undefined;
      panelDoc = undefined;
      panel = readPanel(metaDir(), ws);
      last = "";

      reload();

      if (covered) state = { ...covered.state, listTop: listTopFor(covered.state.sel, 0, Math.max(1, size().rows - 2), files.length) };

      // an agent's edits meanwhile were held: jump to the newest
      followFocus();

      return false;
    };

    /** Apply the panel file: open, retarget or close as it says; after `PANEL_IDLE_MS` with no key, close it. True when the viewer quit. */
    const followPanel = (): boolean => {
      const now = readPanel(metaDir(), ws);

      if (now.open && (!saved || now.seq !== panel.seq)) {
        enterPanel(now);
        draw();
      } else if (!now.open && saved) {
        if (leavePanel()) return true;

        draw();
      } else if (saved) {
        panel = panelStep(panel, { kind: "tick", now: Date.now() });

        if (!panel.open) {
          updatePanel(metaDir(), ws, { kind: "close" });

          if (leavePanel()) return true;

          draw();
        }
      }

      return false;
    };

    const ctxNow = () => {
      const { cols, rows } = size();

      return { starts: doc.starts, docLines: doc.lines.length, summaryLines: summary.length, height: Math.max(1, rows - 2), listWidth: widths(cols, layout).list };
    };

    const absolute = () => files.map((f) => join(f.target.dir, f.file.path));

    /** Show the recent path at `from` or the next one in `dir` that still has a change (`onlyThis`: that path alone); false when none has. */
    const showRecent = (from: number, dir: 1 | -1, onlyThis = false): boolean => {
      const abs = absolute();
      const recent = readFocus(metaDir(), ws)?.recent ?? [];

      for (let i = from; i >= 0 && i < recent.length; i += dir) {
        const at = abs.indexOf(recent[i]!);

        if (at < 0) {
          if (onlyThis) return false;

          continue;
        }

        recentAt = i;
        state = jump(state, ctxNow(), at);

        return true;
      }

      return false;
    };

    /** An agent changed a file: read git again and jump to it. */
    const followFocus = () => {
      const focus = readFocus(metaDir(), ws);

      // while the panel is open an edit does not move the screen; `seenSeq` stays, so the newest applies on close
      if (saved || !focus || focus.seq === seenSeq) return;

      seenSeq = focus.seq;
      reload();
      state = { ...state, summary: false };
      recentAt = 0;
      showRecent(0, 1, true);
      last = "";
      draw();
    };

    /** The view file changed under the viewer (the turns panel picked a turn): show that view. Cached turn diffs make this instant. */
    const followView = () => {
      const now = readDiffView(metaDir(), ws) ?? DEFAULT_VIEW;

      if (saved || sameView(now, view)) return;

      view = now;
      last = "";
      state = { ...state, summary: false };
      reload();
      draw();
    };

    const draw = () => {
      const { cols, rows } = size();
      const { list, right } = widths(cols, layout);
      const body = Math.max(1, rows - 2);
      const total = state.summary ? summary.length : doc.lines.length;
      const shown = state.summary ? summary : doc.lines;
      const base = saved ? panelHead(panelDoc, files, failed) : files.length ? headerLine(view, files.reduce((n, f) => ({ files: n.files + 1, added: n.added + f.entry.added, deleted: n.deleted + f.entry.removed }), { files: 0, added: 0, deleted: 0 })) : failed[0] ?? emptyMessage(ws, view);
      const head = files.length && failed.length ? `${base} ${red(`· ${failed.length} repo${failed.length > 1 ? "s" : ""} failed: ${failed[0]}`)}` : base;
      const out: string[] = [FRAME_START];
      const offset = layout === ViewerLayout.Split ? list + 1 : 0;

      /** The list column and its divider for screen row `y`; the inline layout has none. */
      const listCell =
        layout === ViewerLayout.Split
          ? (y: number) => {
              const entry = files[state.listTop + y - 1]?.entry;
              const cell = y === 0 ? bold(` Files (${files.length})`.padEnd(list).slice(0, list)) : entry ? listRow(entry, state.listTop + y - 1 === state.sel && !state.summary, list) : " ".repeat(list);

              return `${cell}${dim("│")}`;
            }
          : () => "";

      drawn = [];

      const row = (y: number, rightText: string) => {
        const cols = selectedCols(selection, y);
        const clipped = clipAnsi(rightText, right);
        const shown = cols ? paintSelection(clipped, cols[0] - offset, cols[1] === Infinity ? Infinity : cols[1] - offset) : clipped;

        drawn[y] = clipped;
        out.push(`${ESC}[${y + 1};1H${listCell(y)}${shown}${ESC}[K`);
      };

      row(0, head);

      for (let i = 0; i < body; i++) {
        row(i + 1, i + state.top < total ? (shown[state.top + i] ?? "") : "");
      }

      out.push(`${ESC}[${rows};1H${dim((note || (saved ? PANEL_FOOTER : footer(view, state.summary, pane))).slice(0, cols))}${ESC}[K`);
      out.push(FRAME_END);

      const frame = out.join("");

      if (frame === last) return;

      last = frame;
      process.stdout.write(frame);
    };

    /** The plain text under `sel`: each row's covered cells of the right column, rows joined by newlines. */
    const selectedText = (sel: Selection, offset: number): string => {
      const lines: string[] = [];

      for (let y = Math.min(sel.from.row, sel.to.row); y <= Math.max(sel.from.row, sel.to.row); y++) {
        const cols = selectedCols(sel, y);

        if (cols) lines.push(plainCols(drawn[y] ?? "", Math.max(0, cols[0] - offset), cols[1] === Infinity ? Infinity : cols[1] - offset));
      }

      return lines.join("\n").trim();
    };

    const onData = (buf: Buffer) => {
      for (const input of decodeViewerInput(buf.toString())) {
        const offset = layout === ViewerLayout.Split ? widths(size().cols, layout).list + 1 : 0;

        if (input.kind === "drag" || input.kind === "release") {
          if (!dragging || !selection) continue;

          selection = { from: selection.from, to: { col: Math.max(offset, input.col), row: input.row } };

          if (input.kind === "release") {
            dragging = false;

            const text = selectedText(selection, offset);

            if (text) {
              process.stdout.write(copySequence(text));
              note = ` copied ${text.length} character${text.length === 1 ? "" : "s"}`;
            } else selection = undefined;
          }

          continue;
        }

        // any input but the selection's own ends it and its note
        selection = undefined;
        dragging = false;
        note = "";

        if (input.kind === "click" && input.col >= offset) {
          selection = { from: { col: input.col, row: input.row }, to: { col: input.col, row: input.row } };
          dragging = true;
        }

        const next = step(state, input, ctxNow());

        state = next.state;

        if (saved) {
          panel = panelStep(panel, { kind: "input", now: Date.now() });

          // Esc, q and ctrl-c close the panel, not the viewer under it
          if (next.action === "quit") {
            updatePanel(metaDir(), ws, { kind: "close" });

            if (leavePanel()) return;
          }

          if (next.action === "refresh") reload();

          continue;
        }

        if (next.action === "quit") {
          if (!pane) return quit();

          reload();
        }

        if (next.action === "refresh") reload();

        if (next.action === "older") showRecent(recentAt + 1, 1);

        if (next.action === "newer") showRecent(recentAt - 1, -1);

        if (next.action === "mode" || next.action === "scope" || next.action === "context") {
          view = toggled(view, next.action);
          writeDiffView(metaDir(), ws, view);

          last = "";
          reload();
        }
      }

      draw();
    };

    const onResize = () => {
      last = "";
      reload();
      draw();
    };

    const quit = () => {
      if (timer) clearInterval(timer);
      process.stdin.off("data", onData);
      process.stdout.off("resize", onResize);
      process.stdin.setRawMode(false);
      process.stdin.pause();
      process.stdout.write(LEAVE_SCREEN);
      resolve();
    };

    process.stdout.write(ENTER_SCREEN);
    process.stdin.setRawMode(true);
    process.stdin.resume();
    reload();
    showRecent(0, 1);

    // a panel opened before the viewer: its button respawned the column into this
    const first = readPanel(metaDir(), ws);

    if (first.open) enterPanel(first);

    draw();

    timer = setInterval(() => {
      if (!followPanel()) followFocus();

      followView();
    }, FOCUS_POLL_MS);
    process.stdin.on("data", onData);
    process.stdout.on("resize", onResize);
  });
}
