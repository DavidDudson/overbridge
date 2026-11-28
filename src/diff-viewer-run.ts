/**
 * `overbridge diff-viewer`: the tty loop of the diff overlay. A file list in the left quarter, the whole diff side by side on
 * the right (scroll it with j/k, the wheel, page keys); choosing a file in the list only jumps the diff to it. `v` flips
 * focused/full, `c` relaxes the context, `t` flips branch/turn, `s` shows the summary, `q` closes.
 */
import { DEFAULT_VIEW, headerLine, readDiffView, toggled, writeDiffView, type DiffView } from "./diff-view";
import { buildDoc, focusedSummary, loadFiles, type Doc, type LoadedFile } from "./diff-viewer-data";
import { clipAnsi, decodeViewerInput, footer, listRow, listTopFor, step, summaryLines, widths, type ViewerState } from "./diff-viewer";
import { emptyMessage } from "./panes";
import { metaDir } from "./paths";
import { bold, dim, ENTER_SCREEN, LEAVE_SCREEN } from "./term";

const red = (s: string) => `\x1b[31m${s}\x1b[0m`;

const ESC = "\x1b";

export function diffViewer(ws: string): Promise<void> {
  return new Promise((resolve) => {
    let view: DiffView = readDiffView(metaDir(), ws) ?? DEFAULT_VIEW;
    let files: LoadedFile[] = [];
    let doc: Doc = { lines: [], starts: [] };
    let summary: string[] = [];
    let failed: string[] = [];
    let state: ViewerState = { sel: 0, top: 0, listTop: 0, summary: false };
    let last = "";

    const size = () => ({ cols: process.stdout.columns ?? 80, rows: process.stdout.rows ?? 24 });

    /** Read git again and rebuild the lines; the chosen file stays chosen when it is still there. */
    const reload = () => {
      const { right } = widths(size().cols);
      const chosen = files[state.sel]?.entry.label;

      ({ files, failed } = loadFiles(ws, view));
      doc = buildDoc(files, view, right);
      summary = summaryLines(files.map((f) => f.entry), view, focusedSummary(files));

      const sel = Math.max(0, files.findIndex((f) => f.entry.label === chosen));
      const body = Math.max(1, size().rows - 2);
      const top = Math.min(doc.starts[sel] ?? 0, Math.max(0, doc.lines.length - body));

      state = { sel, top: state.summary ? 0 : top, listTop: listTopFor(sel, 0, body, files.length), summary: state.summary };
    };

    const draw = () => {
      const { cols, rows } = size();
      const { list, right } = widths(cols);
      const body = Math.max(1, rows - 2);
      const total = state.summary ? summary.length : doc.lines.length;
      const shown = state.summary ? summary : doc.lines;
      const base = files.length ? headerLine(view, files.reduce((n, f) => ({ files: n.files + 1, added: n.added + f.entry.added, deleted: n.deleted + f.entry.removed }), { files: 0, added: 0, deleted: 0 })) : failed[0] ?? emptyMessage(ws, view);
      const head = files.length && failed.length ? `${base} ${red(`· ${failed.length} repo${failed.length > 1 ? "s" : ""} failed: ${failed[0]}`)}` : base;
      const out: string[] = [];

      const row = (y: number, left: string, rightText: string) => out.push(`${ESC}[${y + 1};1H${left}${dim("│")}${clipAnsi(rightText, right)}${ESC}[K`);

      row(0, bold(` Files (${files.length})`.padEnd(list).slice(0, list)), head);

      for (let i = 0; i < body; i++) {
        const entry = files[state.listTop + i]?.entry;
        row(i + 1, entry ? listRow(entry, state.listTop + i === state.sel && !state.summary, list) : " ".repeat(list), i + state.top < total ? (shown[state.top + i] ?? "") : "");
      }

      out.push(`${ESC}[${rows};1H${dim(footer(view, state.summary).slice(0, cols))}${ESC}[K`);

      const frame = out.join("");

      if (frame === last) return;

      last = frame;
      process.stdout.write(frame);
    };

    const onData = (buf: Buffer) => {
      for (const input of decodeViewerInput(buf.toString())) {
        const { cols, rows } = size();
        const ctx = { starts: doc.starts, docLines: doc.lines.length, summaryLines: summary.length, height: Math.max(1, rows - 2), listWidth: widths(cols).list };
        const next = step(state, input, ctx);

        state = next.state;

        if (next.action === "quit") return quit();

        if (next.action === "refresh") reload();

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
    draw();

    process.stdin.on("data", onData);
    process.stdout.on("resize", onResize);
  });
}
