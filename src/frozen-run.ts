import { Action, Keyset, moveSelection, resolve } from "./keys";
import { frozenRows, FROZEN_CHROME, type FrozenRow, renderFrozen } from "./frozen";
import { pressKey, serverAction } from "./server-net";
import { selfCommand } from "./paths";
import { tryReadState } from "./state";
import { childError, type Finished, type Spawner, spawnAsync } from "./child";
import { errorMessage } from "./util";

/** Runs `overbridge thaw <ws>` as a child so the pane keeps drawing; resolves to the pane's next message, empty on success. */
export async function runThaw(ws: string, spawn: Spawner = spawnAsync): Promise<string> {
  const served = await serverAction("workspace.thaw", { ws }, pressKey(["thaw", ws]), { start: false });

  if (served) return served.status === "done" ? "" : `error: ${served.output.trim() || served.error || `could not thaw ${ws}`}`;

  const result = await spawn([...selfCommand(), "thaw", ws]).catch((cause: unknown): Finished => ({ code: -1, stderr: `could not run overbridge thaw: ${errorMessage(cause)}` }));

  return result.code === 0 ? "" : `error: ${childError(`overbridge thaw ${ws}`, result)}`;
}

/** The iceboxed workspaces as a view another pane hosts (the @work tab): it draws into the rows it is given and takes the keys that pane does not. */
export interface FrozenController {
  /** Re-read state, keeping the last good rows when the read fails; the cursor stays on the same workspace. */
  reload(): void;
  /** The view as `height` rows of `width` columns. */
  lines(height: number, width: number): string[];
  /** Act on `key`; quitting and switching views stay with the host. `redraw` runs once a thaw started by the key ends. */
  key(key: string, redraw: () => void): void;
}

/** Every iceboxed workspace, ticketed or not (a `--task` workspace has no item), with `z` to thaw the selected one. */
export function createFrozenController(thaw: (ws: string) => Promise<string> = runThaw): FrozenController {
  let rows: FrozenRow[] = [];
  let selected = 0;
  let offset = 0;
  // `notice` is the last thaw's outcome; `fault` is why the last state read failed, cleared by the next good one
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
    rows = frozenRows(state);
    const moved = rows.findIndex((r) => r.ws === ws);

    if (moved >= 0) {
      selected = moved;
    }
  };

  const thawSelected = (redraw: () => void) => {
    const chosen = rows[selected];

    if (!chosen || busy) {
      return;
    }

    busy = true;
    notice = `thawing ${chosen.ws}…`;
    void thaw(chosen.ws).then((next) => {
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
      const body = Math.max(1, height - FROZEN_CHROME);

      if (selected < offset) {
        offset = selected;
      }

      if (selected >= offset + body) {
        offset = selected - body + 1;
      }

      const message = !busy && fault ? `error: ${fault}` : notice;

      return renderFrozen(rows, { selected, offset, height, width, message, now: Date.now() });
    },
    key(key, redraw) {
      if (!busy) {
        notice = "";
      }

      const action = resolve(Keyset.frozen, key);

      if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) {
        selected = moveSelection(action, selected, rows.length);
      } else if (action === Action.Freeze) {
        thawSelected(redraw);
      } else if (action === Action.Refresh) {
        reload();
      }
    },
  };
}
