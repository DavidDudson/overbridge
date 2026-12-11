import { childError, type Finished, type Spawner, spawnAsync } from "./child";
import { decodeViewerInput, type ViewerInput } from "./diff-viewer";
import { reportError } from "./engine-error";
import { onResize } from "./frame-budget";
import { Action, Keyset, moveSelection, resolve } from "./keys";
import { awaitsLocalReview, localReviewRows, type LocalReviewRow } from "./local-review";
import { type Chunk, changeRequest, chunkKey, errorChunk, SHIP_PROMPT } from "./local-review-chunks";
import { sameHeads } from "./cleanup-mark";
import { ChunkAction, chunkBodyHeight, chunkScreen, type ChunkUi, initialChunkUi, notesIn, stepChunks } from "./local-review-chunk-ui";
import { loadChunks, realDiffDeps } from "./local-review-diff";
import { LOCAL_REVIEW_CHROME, renderLocalReview } from "./local-review-view";
import { createPanePainter, guardPane } from "./pane-paint";
import { selfCommand } from "./paths";
import { typeInto } from "./send";
import { tryReadState, type WorkspaceState } from "./state";
import { ENTER_SCREEN, frame, LEAVE_SCREEN, plural } from "./term";
import { errorMessage } from "./util";

export const LOCAL_REVIEW_REFRESH_MS = 2_000;

export async function runChild(args: readonly string[], spawn: Spawner = spawnAsync): Promise<string> {
  const what = `overbridge ${args.join(" ")}`;
  const result = await spawn([...selfCommand(), ...args]).catch((cause: unknown): Finished => ({ code: -1, stderr: `could not run ${what}: ${errorMessage(cause)}` }));

  return result.code === 0 ? "" : `error: ${childError(what, result)}`;
}

export interface ReviewDeps {
  live: (ws: string, w: WorkspaceState) => boolean;
  load: (ws: string) => Chunk[];
  type: (ws: string, text: string) => string;
}

export const realReviewDeps = (): ReviewDeps => ({
  live: awaitsLocalReview,
  load: (ws) => loadChunks(ws, realDiffDeps()),
  type: (ws, text) => {
    try {
      typeInto(ws, text);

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

export function createLocalReviewController(run: (args: readonly string[]) => Promise<string> = runChild, now: () => number = Date.now, deps: ReviewDeps = realReviewDeps()): LocalReviewController {
  let rows: LocalReviewRow[] = [];
  let selected = 0;
  let offset = 0;
  let notice = "";
  let fault = "";
  let busy = false;
  let review: Review | undefined;
  let height = 24;
  const kept = new Map<string, ReadonlyMap<string, string>>();
  const approved = new Map<string, string | undefined>();

  const markHeads = (ws: string): Record<string, string> | undefined => {
    const { state, fault: failed } = tryReadState();

    return failed ? undefined : state.workspaces[ws]?.localReview?.heads;
  };

  const reload = () => {
    const { state, fault: failed } = tryReadState();
    fault = failed ?? "";

    if (failed) {
      return;
    }

    const ws = rows[selected]?.ws;
    rows = localReviewRows(state, (ws, e) => reportError("local-review", e, { what: "read a local review row", ws }), deps.live).filter((r) => !approved.has(r.ws) || approved.get(r.ws) !== state.workspaces[r.ws]?.localReview?.at);
    const moved = rows.findIndex((r) => r.ws === ws);

    if (moved >= 0) {
      selected = moved;
    }
  };

  const act = (args: (ws: string) => readonly string[], doing: string, redraw: () => void) => {
    const chosen = rows[selected];

    if (!chosen || busy) {
      return;
    }

    busy = true;
    notice = `${doing} ${chosen.ws}…`;
    void run(args(chosen.ws)).then((next) => {
      busy = false;
      notice = next;
      reload();
      redraw();
    });
  };

  const open = (row: LocalReviewRow) => {
    const chunks = (() => {
      try {
        return deps.load(row.ws);
      } catch (e) {
        reportError("local-review", e, { what: "load the branch diff", ws: row.ws });

        return [errorChunk("", `could not load the branch diff of ${row.ws}: ${errorMessage(e)}`)];
      }
    })();

    review = { row, heads: markHeads(row.ws), chunks, ui: initialChunkUi(kept.get(row.ws)), notice: "" };
  };

  const leave = (r: Review) => {
    kept.set(r.row.ws, r.ui.notes);
    review = undefined;
  };

  const stillCurrent = (r: Review): boolean => {
    const now = markHeads(r.row.ws);

    return rows.some((row) => row.ws === r.row.ws) && now !== undefined && r.heads !== undefined && sameHeads(now, r.heads);
  };

  const deliver = (r: Review, text: string, done: string, after: (ok: boolean) => void, redraw: () => void) => {
    busy = true;
    r.notice = `sending to ${r.row.ws}…`;
    const sent = r.row.iceboxed ? run(["thaw", r.row.ws, "--prompt", text]) : Promise.resolve(deps.type(r.row.ws, text));

    void sent.then((error) => {
      busy = false;
      r.notice = error || done;
      after(!error);
      reload();
      redraw();
    });
  };

  const approve = (r: Review, redraw: () => void) => {
    reload();

    if (!stillCurrent(r)) {
      r.notice = `${r.row.ws} changed since this review opened (a commit, PR or cleared mark): r reloads the diff`;

      return;
    }

    const markAt = tryReadState().state.workspaces[r.row.ws]?.localReview?.at;

    deliver(r, SHIP_PROMPT, "", (ok) => {
      if (ok) {
        approved.set(r.row.ws, markAt);
        notice = `approved: ${r.row.ws} runs ${SHIP_PROMPT}`;
        review = undefined;
      }
    }, redraw);
  };

  const reviewInput = (r: Review, input: ViewerInput, redraw: () => void) => {
    if (busy) {
      return;
    }

    const ctx = { chunks: r.chunks, risks: r.row.risks };
    const step = stepChunks(r.ui, input, { ...ctx, height: chunkBodyHeight(r.ui, ctx, r.row, height) });
    r.ui = step.state;
    r.notice = step.notice ?? "";

    if (step.action === ChunkAction.Back) {
      leave(r);
    } else if (step.action === ChunkAction.Reload) {
      kept.set(r.row.ws, r.ui.notes);
      open(r.row);
    } else if (step.action === ChunkAction.Send) {
      const notes = notesIn(r.ui, r.chunks);
      deliver(r, changeRequest(notes), `sent ${plural(notes.length, "note")} to ${r.row.ws}`, (ok) => {
        if (ok) {
          const sent = new Set(notes.map((n) => chunkKey(n.chunk)));
          r.ui = { ...r.ui, notes: new Map([...r.ui.notes].filter(([key]) => !sent.has(key))) };
          r.row = { ...r.row, iceboxed: false };
          kept.set(r.row.ws, r.ui.notes);
        }
      }, redraw);
    } else if (step.action === ChunkAction.Approve) {
      approve(r, redraw);
    }
  };

  const listKey = (key: string, redraw: () => void) => {
    if (!busy) {
      notice = "";
    }

    const action = resolve(Keyset.localReview, key);
    const chosen = rows[selected];

    if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) {
      selected = moveSelection(action, selected, rows.length);
    } else if (action === Action.Enter && chosen && !busy) {
      open(chosen);
    } else if (action === Action.Freeze && chosen) {
      if (chosen.iceboxed) {
        act((ws) => ["thaw", ws], "thawing", redraw);
      } else {
        notice = `${chosen.ws} is not iceboxed: its tab is open`;
      }
    } else if (action === Action.Delete) {
      act((ws) => ["local-review", "clear", "--ws", ws], "dropping", redraw);
    } else if (action === Action.Refresh) {
      reload();
    }
  };

  const input = (i: ViewerInput, redraw: () => void) => {
    if (review) {
      reviewInput(review, i, redraw);
    } else if (i.kind === "key") {
      listKey(i.key, redraw);
    } else if (i.kind === "wheel") {
      selected = moveSelection(i.lines > 0 ? Action.Down : Action.Up, selected, rows.length);
    }
  };

  return {
    reload,
    reviewing: () => review !== undefined,
    lines(h, width) {
      height = h;

      if (review) {
        return chunkScreen(review.ui, { chunks: review.chunks, risks: review.row.risks }, review.row, { rows: h, cols: width }, review.notice);
      }

      selected = Math.min(selected, Math.max(0, rows.length - 1));
      const body = Math.max(1, h - LOCAL_REVIEW_CHROME);

      if (selected < offset) {
        offset = selected;
      }

      if (selected >= offset + body) {
        offset = selected - body + 1;
      }

      const message = !busy && fault ? `error: ${fault}` : notice;

      return renderLocalReview(rows, { selected, offset, height: h, width, message, now: now() });
    },
    key: (key, redraw) => input({ kind: "key", key }, redraw),
    input,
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
