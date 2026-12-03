/**
 * `overbridge diff-viewer`: the tty loop of the diff overlay. A file list in the left quarter, the whole diff side by side on
 * the right (scroll it with j/k, the wheel, page keys); choosing a file in the list only jumps the diff to it. In the tab's
 * diff column (`pane`) it has no list and shows the diff inline, since the column is too narrow to split. `v` flips
 * focused/full, `c` relaxes the context, `t` flips branch/turn, `s` shows the summary, `q` closes.
 */
import { DEFAULT_VIEW, headerLine, readDiffView, toggled, writeDiffView, type DiffView } from "./diff-view";
import { buildDoc, focusedSummary, loadFiles, type Doc, type LoadedFile } from "./diff-viewer-data";
import { readFocus } from "./diff-focus";
import { clipAnsi, decodeViewerInput, footer, jump, listRow, listTopFor, step, summaryLines, ViewerLayout, widths, type ViewerState } from "./diff-viewer";
import { emptyMessage } from "./panes";
import { metaDir } from "./paths";
import { join } from "node:path";
import { bold, dim, ENTER_SCREEN, LEAVE_SCREEN } from "./term";

const red = (s: string) => `\x1b[31m${s}\x1b[0m`;

const ESC = "\x1b";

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

    const size = () => ({ cols: process.stdout.columns ?? 80, rows: process.stdout.rows ?? 24 });

    /** Read git again and rebuild the lines; the chosen file stays chosen when it is still there. */
    const reload = () => {
      const { right } = widths(size().cols, layout);
      const chosen = files[state.sel]?.entry.label;

      ({ files, failed } = loadFiles(ws, view));
      doc = buildDoc(files, view, right, layout);
      summary = summaryLines(files.map((f) => f.entry), view, focusedSummary(files));

      const sel = Math.max(0, files.findIndex((f) => f.entry.label === chosen));
      const body = Math.max(1, size().rows - 2);
      const top = Math.min(doc.starts[sel] ?? 0, Math.max(0, doc.lines.length - body));

      state = { sel, top: state.summary ? 0 : top, listTop: listTopFor(sel, 0, body, files.length), summary: state.summary };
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

      if (!focus || focus.seq === seenSeq) return;

      seenSeq = focus.seq;
      reload();
      state = { ...state, summary: false };
      recentAt = 0;
      showRecent(0, 1, true);
      last = "";
      draw();
    };

    const draw = () => {
      const { cols, rows } = size();
      const { list, right } = widths(cols, layout);
      const body = Math.max(1, rows - 2);
      const total = state.summary ? summary.length : doc.lines.length;
      const shown = state.summary ? summary : doc.lines;
      const base = files.length ? headerLine(view, files.reduce((n, f) => ({ files: n.files + 1, added: n.added + f.entry.added, deleted: n.deleted + f.entry.removed }), { files: 0, added: 0, deleted: 0 })) : failed[0] ?? emptyMessage(ws, view);
      const head = files.length && failed.length ? `${base} ${red(`· ${failed.length} repo${failed.length > 1 ? "s" : ""} failed: ${failed[0]}`)}` : base;
      const out: string[] = [];

      /** The list column and its divider for screen row `y`; the inline layout has none. */
      const listCell =
        layout === ViewerLayout.Split
          ? (y: number) => {
              const entry = files[state.listTop + y - 1]?.entry;
              const cell = y === 0 ? bold(` Files (${files.length})`.padEnd(list).slice(0, list)) : entry ? listRow(entry, state.listTop + y - 1 === state.sel && !state.summary, list) : " ".repeat(list);

              return `${cell}${dim("│")}`;
            }
          : () => "";

      const row = (y: number, rightText: string) => out.push(`${ESC}[${y + 1};1H${listCell(y)}${clipAnsi(rightText, right)}${ESC}[K`);

      row(0, head);

      for (let i = 0; i < body; i++) {
        row(i + 1, i + state.top < total ? (shown[state.top + i] ?? "") : "");
      }

      out.push(`${ESC}[${rows};1H${dim(footer(view, state.summary, pane).slice(0, cols))}${ESC}[K`);

      const frame = out.join("");

      if (frame === last) return;

      last = frame;
      process.stdout.write(frame);
    };

    const onData = (buf: Buffer) => {
      for (const input of decodeViewerInput(buf.toString())) {
        const next = step(state, input, ctxNow());

        state = next.state;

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

          // in the tab's column the branch scope is read in less: hand the screen back to diff-pane
          if (pane && view.scope === "branch") return quit();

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
    draw();

    timer = setInterval(followFocus, FOCUS_POLL_MS);
    process.stdin.on("data", onData);
    process.stdout.on("resize", onResize);
  });
}
