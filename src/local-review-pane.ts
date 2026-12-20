import { childError, type Finished, type Spawner, spawnAsync } from "./child";
import { decodeViewerInput, type ViewerInput } from "./viewer-input";
import { reportError } from "./engine-error";
import { onResize } from "./frame-budget";
import { Action, Keyset, moveSelection, resolve } from "./keys";
import { awaitsLocalReview, clearLocalReview, localReviewRows, type LocalReviewRow } from "./local-review";
import { type Chunk, changeRequest, chunkKey, errorChunk, SHIP_PROMPT } from "./local-review-chunks";
import { sameHeads } from "./cleanup-mark";
import { ChunkAction, chunkBodyHeight, chunkScreen, type ChunkUi, initialChunkUi, notesIn, stepChunks } from "./local-review-chunk-ui";
import { loadChunks, realDiffDeps } from "./local-review-diff";
import { LOCAL_REVIEW_CHROME, renderLocalReview } from "./local-review-view";
import { createPanePainter, guardPane } from "./pane-paint";
import { selfCommand } from "./paths";
import { sendInto } from "./send";
import { tryReadState, type WorkspaceState } from "./state";
import { ENTER_SCREEN, frame, LEAVE_SCREEN, plural } from "./term";
import { errorMessage } from "./util";

const LOCAL_REVIEW_REFRESH_MS = 2_000;

async function runChild(args: readonly string[], spawn: Spawner = spawnAsync): Promise<string> {
  const what = `overbridge ${args.join(" ")}`;
  const result = await spawn([...selfCommand(), ...args]).catch((cause: unknown): Finished => ({ code: -1, stderr: `could not run ${what}: ${errorMessage(cause)}` }));

  return result.code === 0 ? "" : `error: ${childError(what, result)}`;
}

export interface ReviewDeps {
  live: (ws: string, w: WorkspaceState) => boolean;
  load: (ws: string) => Chunk[];
  type: (ws: string, text: string) => string | Promise<string>;
  clear: (ws: string) => string;
}

const realReviewDeps = (): ReviewDeps => ({
  live: awaitsLocalReview,
  clear: (ws) => {
    try {
      clearLocalReview(ws);

      return "";
    } catch (e) {
      return `error: ${errorMessage(e)}`;
    }
  },
  load: (ws) => loadChunks(ws, realDiffDeps()),
  type: async (ws, text) => {
    try {
      await sendInto(ws, text);

      return "";
    } catch (e) {
      return `error: ${errorMessage(e)}`;
    }
  },
});

interface Review {
  row: LocalReviewRow;
  heads: Record<string, string> | undefined;
  chunks: Chunk[];
  ui: ChunkUi;
  notice: string;
}

export interface LocalReviewController {
  reload(): void;
  reviewing(): boolean;
  lines(height: number, width: number): string[];
  key(key: string, redraw: () => void): void;
  input(input: ViewerInput, redraw: () => void): void;
}

class LocalReviewPane {
  rows: LocalReviewRow[] = [];
  selected = 0;
  offset = 0;
  notice = "";
  fault = "";
  busy = false;
  review: Review | undefined;
  height = 24;
  readonly kept = new Map<string, ReadonlyMap<string, string>>();
  readonly approved = new Map<string, string | undefined>();

  constructor(
    private readonly run: (args: readonly string[]) => Promise<string>,
    private readonly now: () => number,
    private readonly deps: ReviewDeps,
  ) {}

  private markHeads(ws: string): Record<string, string> | undefined {
    const { state, fault: failed } = tryReadState();

    return failed ? undefined : state.workspaces[ws]?.localReview?.heads;
  }

  reload(): void {
    const { state, fault: failed } = tryReadState();
    this.fault = failed ?? "";

    if (failed) {
      return;
    }

    const ws = this.rows[this.selected]?.ws;
    this.rows = localReviewRows(state, (w, e) => reportError("local-review", e, { what: "read a local review row", ws: w }), this.deps.live).filter(
      (r) => !this.approved.has(r.ws) || this.approved.get(r.ws) !== state.workspaces[r.ws]?.localReview?.at,
    );
    const moved = this.rows.findIndex((r) => r.ws === ws);

    if (moved >= 0) {
      this.selected = moved;
    }
  }

  private act(args: (ws: string) => readonly string[], doing: string, redraw: () => void): void {
    const chosen = this.rows[this.selected];

    if (!chosen || this.busy) {
      return;
    }

    this.busy = true;
    this.notice = `${doing} ${chosen.ws}…`;
    void this.run(args(chosen.ws)).then((next) => {
      this.busy = false;
      this.notice = next;
      this.reload();
      redraw();
    });
  }

  private drop(redraw: () => void): void {
    const chosen = this.rows[this.selected];

    if (!chosen || this.busy) {
      return;
    }

    this.notice = this.deps.clear(chosen.ws);
    this.reload();
    redraw();
  }

  private open(row: LocalReviewRow): void {
    const chunks = (() => {
      try {
        return this.deps.load(row.ws);
      } catch (e) {
        reportError("local-review", e, { what: "load the branch diff", ws: row.ws });

        return [errorChunk("", `could not load the branch diff of ${row.ws}: ${errorMessage(e)}`)];
      }
    })();

    this.review = { row, heads: this.markHeads(row.ws), chunks, ui: initialChunkUi(this.kept.get(row.ws)), notice: "" };
  }

  private leave(r: Review): void {
    this.kept.set(r.row.ws, r.ui.notes);
    this.review = undefined;
  }

  private stillCurrent(r: Review): boolean {
    const now = this.markHeads(r.row.ws);

    return this.rows.some((row) => row.ws === r.row.ws) && now !== undefined && r.heads !== undefined && sameHeads(now, r.heads);
  }

  private deliver(r: Review, text: string, done: string, after: (ok: boolean) => void, redraw: () => void): void {
    this.busy = true;
    r.notice = `sending to ${r.row.ws}…`;
    const sent = r.row.iceboxed ? this.run(["thaw", r.row.ws, "--prompt", text]) : Promise.resolve(this.deps.type(r.row.ws, text));

    void sent.then((error) => {
      this.busy = false;
      r.notice = error || done;
      after(!error);
      this.reload();
      redraw();
    });
  }

  private approve(r: Review, redraw: () => void): void {
    this.reload();

    if (!this.stillCurrent(r)) {
      r.notice = `${r.row.ws} changed since this review opened (a commit, PR or cleared mark): r reloads the diff`;

      return;
    }

    const markAt = tryReadState().state.workspaces[r.row.ws]?.localReview?.at;

    this.deliver(r, SHIP_PROMPT, "", (ok) => {
      if (ok) {
        this.approved.set(r.row.ws, markAt);
        this.notice = `approved: ${r.row.ws} runs ${SHIP_PROMPT}`;
        this.review = undefined;
      }
    }, redraw);
  }

  private send(r: Review, redraw: () => void): void {
    const notes = notesIn(r.ui, r.chunks);

    this.deliver(r, changeRequest(notes), `sent ${plural(notes.length, "note")} to ${r.row.ws}`, (ok) => {
      if (ok) {
        const sent = new Set(notes.map((n) => chunkKey(n.chunk)));
        r.ui = { ...r.ui, notes: new Map([...r.ui.notes].filter(([key]) => !sent.has(key))) };
        r.row = { ...r.row, iceboxed: false };
        this.kept.set(r.row.ws, r.ui.notes);
      }
    }, redraw);
  }

  private reviewInput(r: Review, input: ViewerInput, redraw: () => void): void {
    if (this.busy) {
      return;
    }

    const ctx = { chunks: r.chunks, risks: r.row.risks };
    const step = stepChunks(r.ui, input, { ...ctx, height: chunkBodyHeight(r.ui, ctx, r.row, this.height) });
    r.ui = step.state;
    r.notice = step.notice ?? "";

    if (step.action === ChunkAction.Back) {
      this.leave(r);
    } else if (step.action === ChunkAction.Reload) {
      this.kept.set(r.row.ws, r.ui.notes);
      this.open(r.row);
    } else if (step.action === ChunkAction.Send) {
      this.send(r, redraw);
    } else if (step.action === ChunkAction.Approve) {
      this.approve(r, redraw);
    }
  }

  private listKey(key: string, redraw: () => void): void {
    if (!this.busy) {
      this.notice = "";
    }

    const action = resolve(Keyset.localReview, key);
    const chosen = this.rows[this.selected];

    if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) {
      this.selected = moveSelection(action, this.selected, this.rows.length);
    } else if (action === Action.Enter && chosen && !this.busy) {
      this.open(chosen);
    } else if (action === Action.Freeze && chosen) {
      if (chosen.iceboxed) {
        this.act((ws) => ["thaw", ws], "thawing", redraw);
      } else {
        this.notice = `${chosen.ws} is not iceboxed: its tab is open`;
      }
    } else if (action === Action.Delete) {
      this.drop(redraw);
    } else if (action === Action.Refresh) {
      this.reload();
    }
  }

  input(i: ViewerInput, redraw: () => void): void {
    if (this.review) {
      this.reviewInput(this.review, i, redraw);
    } else if (i.kind === "key") {
      this.listKey(i.key, redraw);
    } else if (i.kind === "wheel") {
      this.selected = moveSelection(i.lines > 0 ? Action.Down : Action.Up, this.selected, this.rows.length);
    }
  }

  lines(h: number, width: number): string[] {
    this.height = h;

    if (this.review) {
      return chunkScreen(this.review.ui, { chunks: this.review.chunks, risks: this.review.row.risks }, this.review.row, { rows: h, cols: width }, this.review.notice);
    }

    this.selected = Math.min(this.selected, Math.max(0, this.rows.length - 1));
    const body = Math.max(1, h - LOCAL_REVIEW_CHROME);

    if (this.selected < this.offset) {
      this.offset = this.selected;
    }

    if (this.selected >= this.offset + body) {
      this.offset = this.selected - body + 1;
    }

    const message = !this.busy && this.fault ? `error: ${this.fault}` : this.notice;

    return renderLocalReview(this.rows, { selected: this.selected, offset: this.offset, height: h, width, message, now: this.now() });
  }
}

export function createLocalReviewController(run: (args: readonly string[]) => Promise<string> = runChild, now: () => number = Date.now, deps: ReviewDeps = realReviewDeps()): LocalReviewController {
  const pane = new LocalReviewPane(run, now, deps);

  return {
    reload: () => pane.reload(),
    reviewing: () => pane.review !== undefined,
    lines: (h, width) => pane.lines(h, width),
    key: (key, redraw) => pane.input({ kind: "key", key }, redraw),
    input: (i, redraw) => pane.input(i, redraw),
  };
}

export async function localReviewPane(): Promise<void> {
  guardPane("local-review-pane");
  const controller = createLocalReviewController();
  const painter = createPanePainter();

  const size = () => ({ height: process.stdout.rows || 24, width: process.stdout.columns || 80 });

  const draw = () => {
    const { height, width } = size();
    painter.paint(frame(controller.lines(height, width), height, width));
  };

  const quit = () => {
    process.stdout.write(LEAVE_SCREEN);
    process.stdin.setRawMode?.(false);
    process.exit(0);
  };

  process.stdout.write(ENTER_SCREEN);
  process.stdin.setRawMode?.(true);
  process.stdin.setEncoding("utf8");

  process.stdin.on("data", (data: string) => {
    for (const input of decodeViewerInput(data)) {
      if (input.kind === "key" && !controller.reviewing() && resolve(Keyset.localReview, input.key) === Action.Quit) {
        quit();
      }

      controller.input(input, draw);
    }

    draw();
  });

  onResize(process.stdout, draw, () => painter.invalidate());
  setInterval(() => {
    controller.reload();
    draw();
  }, LOCAL_REVIEW_REFRESH_MS);
  controller.reload();
  draw();
  await new Promise(() => {});
}
