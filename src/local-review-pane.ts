import { childError, type Finished, type Spawner, spawnAsync } from "./child";
import { reportError } from "./engine-error";
import { onResize } from "./frame-budget";
import { Action, Keyset, moveSelection, resolve } from "./keys";
import { localReviewRows, type LocalReviewRow } from "./local-review";
import { LOCAL_REVIEW_CHROME, renderLocalReview } from "./local-review-view";
import { createPanePainter, guardPane } from "./pane-paint";
import { selfCommand } from "./paths";
import { tryReadState } from "./state";
import { decodeInput, ENTER_SCREEN, frame, LEAVE_SCREEN } from "./term";
import { errorMessage } from "./util";

export const LOCAL_REVIEW_REFRESH_MS = 2_000;

export async function runChild(args: readonly string[], spawn: Spawner = spawnAsync): Promise<string> {
  const what = `overbridge ${args.join(" ")}`;
  const result = await spawn([...selfCommand(), ...args]).catch((cause: unknown): Finished => ({ code: -1, stderr: `could not run ${what}: ${errorMessage(cause)}` }));

  return result.code === 0 ? "" : `error: ${childError(what, result)}`;
}

export interface LocalReviewController {
  reload(): void;
  lines(height: number, width: number): string[];
  key(key: string, redraw: () => void): void;
}

export function createLocalReviewController(run: (args: readonly string[]) => Promise<string> = runChild, now: () => number = Date.now): LocalReviewController {
  let rows: LocalReviewRow[] = [];
  let selected = 0;
  let offset = 0;
  let notice = "";
  let fault = "";
  let busy = false;

  const reload = () => {
    const { state, fault: failed } = tryReadState();
    fault = failed ?? "";

    if (failed) {
      return;
    }

    const ws = rows[selected]?.ws;
    rows = localReviewRows(state, (ws, e) => reportError("local-review", e, { what: "read a local review row", ws }));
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

  return {
    reload,
    lines(height, width) {
      selected = Math.min(selected, Math.max(0, rows.length - 1));
      const body = Math.max(1, height - LOCAL_REVIEW_CHROME);

      if (selected < offset) {
        offset = selected;
      }

      if (selected >= offset + body) {
        offset = selected - body + 1;
      }

      const message = !busy && fault ? `error: ${fault}` : notice;

      return renderLocalReview(rows, { selected, offset, height, width, message, now: now() });
    },
    key(key, redraw) {
      if (!busy) {
        notice = "";
      }

      const action = resolve(Keyset.localReview, key);

      if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) {
        selected = moveSelection(action, selected, rows.length);
      } else if (action === Action.Enter) {
        act((ws) => ["thaw", ws], "thawing", redraw);
      } else if (action === Action.Delete) {
        act((ws) => ["local-review", "clear", "--ws", ws], "dropping", redraw);
      } else if (action === Action.Refresh) {
        reload();
      }
    },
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
    for (const input of decodeInput(data)) {
      if (input.kind !== "key") {
        continue;
      }

      if (resolve(Keyset.localReview, input.key) === Action.Quit) {
        quit();
      }

      controller.key(input.key, draw);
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
