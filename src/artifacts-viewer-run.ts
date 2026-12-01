/**
 * `overbridge artifacts viewer`: the tty loop of the artifacts overlay. A list of the workspace's artifacts (or every
 * workspace's) in the left third, the chosen one rendered on the right.
 */
import { type Artifact, artifactText, scanArtifacts } from "./artifacts";
import { listRow, renderMarkdown, viewStep, VIEW_LEGEND, type ViewState } from "./artifacts-view";
import { clipAnsi, decodeViewerInput } from "./diff-viewer";
import { bold, dim, ENTER_SCREEN, LEAVE_SCREEN } from "./term";

const ESC = "\x1b";

export function artifactsViewer(ws: string | undefined, startId?: string): Promise<void> {
  return new Promise((resolve) => {
    let state: ViewState = { sel: 0, top: 0, all: ws === undefined };
    let list: Artifact[] = [];
    let doc: string[] = [];
    let last = "";

    const size = () => ({ cols: process.stdout.columns ?? 80, rows: process.stdout.rows ?? 24 });
    const listWidth = () => Math.max(24, Math.floor(size().cols / 3));

    const render = () => {
      const chosen = list[state.sel];
      doc = chosen ? renderMarkdown(artifactText(chosen), size().cols - listWidth() - 3) : [];
    };

    const reload = () => {
      const keep = list[state.sel]?.id;

      try {
        list = scanArtifacts(state.all ? undefined : ws);
      } catch {
        // keep the last good list: a half-written file must not leave the terminal in raw mode
      }


      const at = keep ? list.findIndex((a) => a.id === keep) : -1;
      const wanted = startId && keep === undefined ? list.findIndex((a) => a.id === startId || `${a.ws}:${a.id}` === startId) : -1;
      state = { ...state, sel: Math.max(0, at >= 0 ? at : wanted), top: at >= 0 ? state.top : 0 };
      render();
    };

    const draw = () => {
      const { cols, rows } = size();
      const left = listWidth();
      const right = cols - left - 3;
      const body = Math.max(1, rows - 2);
      const now = Date.now();
      const listTop = Math.max(0, Math.min(state.sel - Math.floor(body / 2), list.length - body));
      const chosen = list[state.sel];
      const out: string[] = [];

      const row = (y: number, l: string, r: string) => out.push(`${ESC}[${y + 1};1H${clipAnsi(l, left).padEnd(left)}${dim(" │ ")}${clipAnsi(r, right)}${ESC}[K`);

      row(0, bold(` Artifacts (${list.length}) · ${state.all ? "all workspaces" : ws}`), chosen ? bold(`${chosen.title}`) + dim(`  ${chosen.kind} · ${chosen.source} · ${chosen.ws}`) : "");

      for (let i = 0; i < body; i++) {
        const a = list[listTop + i];
        row(i + 1, a ? listRow(a, left, now, state.all, listTop + i === state.sel) : "", doc[state.top + i] ?? (list.length === 0 && i === 0 ? dim("nothing yet: plans, handoffs, reviews and registered content show here") : ""));
      }

      out.push(`${ESC}[${rows};1H${dim(VIEW_LEGEND.slice(0, cols))}${ESC}[K`);
      const frame = out.join("");

      if (frame === last) return;

      last = frame;
      process.stdout.write(frame);
    };

    const onData = (buf: Buffer) => {
      for (const input of decodeViewerInput(buf.toString())) {
        const next = viewStep(state, input, { count: list.length, docLines: doc.length, height: Math.max(1, size().rows - 2) });
        const picked = next.state.sel !== state.sel;
        state = next.state;

        if (next.action === "quit") return quit();

        if (next.action === "reload" || next.action === "scope") reload();
        else if (picked) render();
      }

      draw();
    };

    const onResize = () => {
      last = "";
      render();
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
