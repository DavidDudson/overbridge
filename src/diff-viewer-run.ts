/**
 * `overbridge diff-viewer`: the tty loop of the diff overlay. A file list in the left quarter, the whole diff side by side on
 * the right (scroll it with j/k, the wheel, page keys); choosing a file in the list only jumps the diff to it. In the tab's
 * diff column (`pane`) it has no list and shows the diff inline, since the column is too narrow to split. `v` flips
 * focused/full, `c` relaxes the context, `t` flips branch/turn, `s` shows the summary, `q` closes.
 * A button can open the targeted panel (`diff-panel.ts`) over all of that: one edit's hunk or one turn's change set, which
 * takes the screen until Esc, a second click or `PANEL_IDLE_MS` with no key. The diff it covers is kept as it was.
 */
import { DEFAULT_VIEW, headerLine, readDiffView, sameView, toggled, writeDiffView, type DiffView } from "./diff-view";
import { buildDoc, focusedSummary, loadFiles, visibleFiles, type Doc, type LoadedFile } from "./diff-viewer-data";
import { readFocus } from "./diff-focus";
import { CLOSED, panelStep, readPanel, updatePanel, type PanelState } from "./diff-panel";
import { loadPanel, type PanelDoc } from "./diff-panel-data";
import { clipAnsi, decodeViewerInput, footer, jump, listRow, listTopFor, paintSelection, selectedCols, selectedText, shiftCols, step, summaryLines, ViewerLayout, widths, type Selection, type ViewerState } from "./diff-viewer";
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

type ViewerInputEvent = ReturnType<typeof decodeViewerInput>[number];

type DragEvent = Extract<ViewerInputEvent, { kind: "drag" | "release" }>;

type ViewerAction = ReturnType<typeof step>["action"];

type Saved = { files: LoadedFile[]; failed: string[]; doc: Doc; summary: string[]; state: ViewerState };

/** The mutable state and the handlers of one running viewer. */
class DiffViewerSession {
  private readonly layout: ViewerLayout;
  private view: DiffView;
  private files: LoadedFile[] = [];
  private doc: Doc = { lines: [], starts: [] };
  private summary: string[] = [];
  private failed: string[] = [];
  private state: ViewerState = { sel: 0, top: 0, listTop: 0, summary: false };
  private last = "";
  private seenSeq: number;
  /** Which of the focus file's recent paths the diff shows: 0 is the newest. */
  private recentAt = 0;
  private timer: ReturnType<typeof setInterval> | undefined;
  /** The panel as the viewer last applied it; `lastInputAt` is the viewer's own clock, so a key costs no write. */
  private panel: PanelState = CLOSED;
  /** The diff the panel covers, kept while it is open and put back on close. */
  private saved: Saved | undefined;
  private panelDoc: PanelDoc | undefined;
  /** The mouse selection in screen cells, kept (inverted) until the next input; `dragging` while the button is down. */
  private selection: Selection | undefined;
  private dragging = false;
  /** The right column's text as last drawn, row by row: what a selection copies. */
  private drawn: string[] = [];
  /** What the last copy did, shown in the footer until the next input. */
  private note = "";

  constructor(
    private readonly ws: string,
    private readonly pane: boolean,
    private readonly resolve: () => void,
  ) {
    this.layout = pane ? ViewerLayout.Inline : ViewerLayout.Split;
    this.view = readDiffView(metaDir(), ws) ?? DEFAULT_VIEW;
    this.seenSeq = readFocus(metaDir(), ws)?.seq ?? 0;
  }

  start(): void {
    process.stdout.write(ENTER_SCREEN);
    process.stdin.setRawMode(true);
    process.stdin.resume();
    this.reload();
    this.showRecent(0, 1);

    // a panel opened before the viewer: its button respawned the column into this
    const first = readPanel(metaDir(), this.ws);

    if (first.open) this.enterPanel(first);

    this.draw();

    this.timer = setInterval(() => {
      if (!this.followPanel()) this.followFocus();

      this.followView();
    }, FOCUS_POLL_MS);
    process.stdin.on("data", this.onData);
    process.stdout.on("resize", this.onResize);
  }

  private size() {
    return { cols: process.stdout.columns ?? 80, rows: process.stdout.rows ?? 24 };
  }

  private rightWidth(): number {
    return widths(this.size().cols, this.layout).right;
  }

  /** Read git again and rebuild the lines; the chosen file stays chosen when it is still there. */
  private reload(): void {
    this.selection = undefined;
    this.dragging = false;

    if (this.saved) return this.loadPanelDoc();

    const chosen = this.files[this.state.sel]?.entry.label;
    const loaded = loadFiles(this.ws, this.view);

    this.failed = loaded.failed;
    this.files = visibleFiles(loaded.files, this.view);
    this.doc = buildDoc(this.files, this.view, this.rightWidth(), this.layout);
    this.summary = summaryLines(this.files.map((f) => f.entry), this.view, focusedSummary(loaded.files));

    const sel = Math.max(0, this.files.findIndex((f) => f.entry.label === chosen));
    const body = Math.max(1, this.size().rows - 2);
    const top = Math.min(this.doc.starts[sel] ?? 0, Math.max(0, this.doc.lines.length - body));

    this.state = { sel, top: this.state.summary ? 0 : top, listTop: listTopFor(sel, 0, body, this.files.length), summary: this.state.summary };
  }

  /** Read the panel's target again and lay it out: focused whatever the view says, since an edit's hunk has no full-file form. */
  private loadPanelDoc(): void {
    if (!this.panel.open) return;

    this.panelDoc = loadPanel(this.ws, this.panel.target);
    ({ files: this.files, failed: this.failed } = this.panelDoc);
    this.doc = buildDoc(this.files, { ...this.view, mode: "focused" }, this.rightWidth(), this.layout);
    this.summary = [];
    this.state = { sel: 0, top: 0, listTop: 0, summary: false };
  }

  /** The panel opened (or moved to another target): keep what is shown and show it. */
  private enterPanel(next: PanelState): void {
    if (!this.saved) this.saved = { files: this.files, failed: this.failed, doc: this.doc, summary: this.summary, state: this.state };

    this.panel = next.open ? { ...next, lastInputAt: Date.now() } : next;
    this.loadPanelDoc();
    this.last = "";
  }

  /** The panel closed: the covered diff comes back as it was. True when the viewer quit. */
  private leavePanel(): boolean {
    const covered = this.saved;

    this.saved = undefined;
    this.panelDoc = undefined;
    this.panel = readPanel(metaDir(), this.ws);
    this.last = "";

    this.reload();

    if (covered) this.state = { ...covered.state, listTop: listTopFor(covered.state.sel, 0, Math.max(1, this.size().rows - 2), this.files.length) };

    // an agent's edits meanwhile were held: jump to the newest
    this.followFocus();

    return false;
  }

  /** Apply the panel file: open, retarget or close as it says; after `PANEL_IDLE_MS` with no key, close it. True when the viewer quit. */
  private followPanel(): boolean {
    const now = readPanel(metaDir(), this.ws);

    if (now.open && (!this.saved || now.seq !== this.panel.seq)) {
      this.enterPanel(now);
      this.draw();
    } else if (!now.open && this.saved) {
      if (this.leavePanel()) return true;

      this.draw();
    } else if (this.saved) {
      return this.tickPanel();
    }

    return false;
  }

  private tickPanel(): boolean {
    this.panel = panelStep(this.panel, { kind: "tick", now: Date.now() });

    if (this.panel.open) return false;

    updatePanel(metaDir(), this.ws, { kind: "close" });

    if (this.leavePanel()) return true;

    this.draw();

    return false;
  }

  private ctxNow() {
    const { cols, rows } = this.size();

    return { starts: this.doc.starts, docLines: this.doc.lines.length, summaryLines: this.summary.length, height: Math.max(1, rows - 2), listWidth: widths(cols, this.layout).list };
  }

  private absolute(): string[] {
    return this.files.map((f) => join(f.target.dir, f.file.path));
  }

  /** Show the recent path at `from` or the next one in `dir` that still has a change (`onlyThis`: that path alone); false when none has. */
  private showRecent(from: number, dir: 1 | -1, onlyThis = false): boolean {
    const abs = this.absolute();
    const recent = readFocus(metaDir(), this.ws)?.recent ?? [];

    for (let i = from; i >= 0 && i < recent.length; i += dir) {
      const at = abs.indexOf(recent[i]!);

      if (at < 0) {
        if (onlyThis) return false;

        continue;
      }

      this.recentAt = i;
      this.state = jump(this.state, this.ctxNow(), at);

      return true;
    }

    return false;
  }

  /** An agent changed a file: read git again and jump to it. */
  private followFocus(): void {
    const focus = readFocus(metaDir(), this.ws);

    // while the panel is open an edit does not move the screen; `seenSeq` stays, so the newest applies on close
    if (this.saved || !focus || focus.seq === this.seenSeq) return;

    this.seenSeq = focus.seq;
    this.reload();
    this.state = { ...this.state, summary: false };
    this.recentAt = 0;
    this.showRecent(0, 1, true);
    this.last = "";
    this.draw();
  }

  /** The view file changed under the viewer (the turns panel picked a turn): show that view. Cached turn diffs make this instant. */
  private followView(): void {
    const now = readDiffView(metaDir(), this.ws) ?? DEFAULT_VIEW;

    if (this.saved || sameView(now, this.view)) return;

    this.view = now;
    this.last = "";
    this.state = { ...this.state, summary: false };
    this.reload();
    this.draw();
  }

  private baseHead(): string {
    const { files, failed, view } = this;

    if (this.saved) return panelHead(this.panelDoc, files, failed);

    if (!files.length) return failed[0] ?? emptyMessage(this.ws, view);

    return headerLine(view, files.reduce((n, f) => ({ files: n.files + 1, added: n.added + f.entry.added, deleted: n.deleted + f.entry.removed }), { files: 0, added: 0, deleted: 0 }));
  }

  private head(): string {
    const base = this.baseHead();
    const { files, failed } = this;

    return files.length && failed.length ? `${base} ${red(`· ${failed.length} repo${failed.length > 1 ? "s" : ""} failed: ${failed[0]}`)}` : base;
  }

  /** The list column and its divider for screen row `y`; the inline layout has none. */
  private listCell(y: number, list: number): string {
    if (this.layout !== ViewerLayout.Split) return "";

    const { files, state } = this;
    const entry = files[state.listTop + y - 1]?.entry;
    const cell = y === 0 ? bold(` Files (${files.length})`.padEnd(list).slice(0, list)) : entry ? listRow(entry, state.listTop + y - 1 === state.sel && !state.summary, list) : " ".repeat(list);

    return `${cell}${dim("│")}`;
  }

  private draw(): void {
    const { cols, rows } = this.size();
    const { list, right } = widths(cols, this.layout);
    const body = Math.max(1, rows - 2);
    const total = this.state.summary ? this.summary.length : this.doc.lines.length;
    const shown = this.state.summary ? this.summary : this.doc.lines;
    const out: string[] = [FRAME_START];
    const offset = this.layout === ViewerLayout.Split ? list + 1 : 0;

    this.drawn = [];

    const row = (y: number, rightText: string) => {
      const selected = selectedCols(this.selection, y);
      const clipped = clipAnsi(rightText, right);
      const cell = selected ? paintSelection(clipped, ...shiftCols(selected, offset)) : clipped;

      this.drawn[y] = clipped;
      out.push(`${ESC}[${y + 1};1H${this.listCell(y, list)}${cell}${ESC}[K`);
    };

    row(0, this.head());

    for (let i = 0; i < body; i++) {
      row(i + 1, i + this.state.top < total ? (shown[this.state.top + i] ?? "") : "");
    }

    const foot = this.note || (this.saved ? PANEL_FOOTER : footer(this.view, this.state.summary, this.pane));

    out.push(`${ESC}[${rows};1H${dim(foot.slice(0, cols))}${ESC}[K`);
    out.push(FRAME_END);

    const frame = out.join("");

    if (frame === this.last) return;

    this.last = frame;
    process.stdout.write(frame);
  }

  /** A drag or release extends the mouse selection; a release copies it. */
  private dragSelect(input: DragEvent, offset: number): void {
    if (!this.dragging || !this.selection) return;

    this.selection = { from: this.selection.from, to: { col: Math.max(offset, input.col), row: input.row } };

    if (input.kind !== "release") return;

    this.dragging = false;

    const { from, to } = this.selection;
    const text = from.col === to.col && from.row === to.row ? "" : selectedText(this.drawn, this.selection, offset);

    if (!text) {
      this.selection = undefined;

      return;
    }

    process.stdout.write(copySequence(text));

    const count = [...text].length;

    this.note = ` copied ${count} character${count === 1 ? "" : "s"}`;
  }

  /** An input while the panel is open: it counts as activity, and Esc, q and ctrl-c close the panel, not the viewer under it. */
  private panelInput(action: ViewerAction): boolean {
    this.panel = panelStep(this.panel, { kind: "input", now: Date.now() });

    if (action === "quit") {
      updatePanel(metaDir(), this.ws, { kind: "close" });

      if (this.leavePanel()) return true;
    }

    if (action === "refresh") this.reload();

    return false;
  }

  /** The action of an input on the diff itself. True when the viewer quit. */
  private viewerAction(action: ViewerAction): boolean {
    if (action === "quit") {
      if (!this.pane) {
        this.quit();

        return true;
      }

      this.reload();
    }

    if (action === "refresh") this.reload();

    if (action === "older") this.showRecent(this.recentAt + 1, 1);

    if (action === "newer") this.showRecent(this.recentAt - 1, -1);

    if (action === "mode" || action === "scope" || action === "context") {
      this.view = toggled(this.view, action);
      writeDiffView(metaDir(), this.ws, this.view);

      this.last = "";
      this.reload();
    }

    return false;
  }

  /** One decoded input. True when the viewer closed and the rest of the batch is moot. */
  private handleInput(input: ViewerInputEvent): boolean {
    const offset = this.layout === ViewerLayout.Split ? widths(this.size().cols, this.layout).list + 1 : 0;

    if (input.kind === "drag" || input.kind === "release") {
      this.dragSelect(input, offset);

      return false;
    }

    // any input but the selection's own ends it and its note
    this.selection = undefined;
    this.dragging = false;
    this.note = "";

    if (input.kind === "click" && input.col >= offset) {
      this.selection = { from: { col: input.col, row: input.row }, to: { col: input.col, row: input.row } };
      this.dragging = true;
    }

    const next = step(this.state, input, this.ctxNow());

    this.state = next.state;

    return this.saved ? this.panelInput(next.action) : this.viewerAction(next.action);
  }

  private readonly onData = (buf: Buffer): void => {
    for (const input of decodeViewerInput(buf.toString())) {
      if (this.handleInput(input)) return;
    }

    this.draw();
  };

  private readonly onResize = (): void => {
    this.last = "";
    this.reload();
    this.draw();
  };

  private quit(): void {
    if (this.timer) clearInterval(this.timer);

    process.stdin.off("data", this.onData);
    process.stdout.off("resize", this.onResize);
    process.stdin.setRawMode(false);
    process.stdin.pause();
    process.stdout.write(LEAVE_SCREEN);
    this.resolve();
  }
}

/** `pane`: the tab's own diff column, which never closes: `q` reads git again instead. */
export function diffViewer(ws: string, pane = false): Promise<void> {
  // no terminal to draw on or read keys from: return so the caller can back off
  if (!process.stdin.isTTY || !process.stdout.isTTY) return Promise.resolve();

  return new Promise((resolve) => new DiffViewerSession(ws, pane, resolve).start());
}
