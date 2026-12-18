/**
 * The review pane's tty loop and the real dependencies of `overbridge propose`. `showReview` puts the pane where the diff is: the tab's
 * diff column is respawned into it, and when the user is done the same process becomes the diff pane again; a tab with no diff
 * column gets a floating pane instead.
 */
import { existsSync, readFileSync } from "node:fs";
import { act, type ActDeps } from "./change-proposal-act";
import { applyDiff, openEditor } from "./change-proposal-apply";
import type { ProposeDeps } from "./change-proposal-cmd";
import { readBatch, updateBatch } from "./change-proposal-store";
import { bodyHeight, bodyOf, currentOf, initialUi, screen, settle, stepUi, type UiState } from "./change-proposal-ui";
import { isDone } from "./change-proposal";
import { decodeViewerInput } from "./diff-viewer";
import { onResize } from "./frame-budget";
import { defaultMux, type Mux } from "./mux";
import { createPanePainter, guardPane } from "./pane-paint";
import { findPane, paneTitle } from "./pane-title";
import { currentWorkspace, metaDir, selfCommand, wsDir } from "./paths";
import { pidAlive } from "./proc";
import { typeInto } from "./send";
import { ENTER_SCREEN, frame, LEAVE_SCREEN } from "./term";
import { run } from "./util";

/** How often the pane looks at the batch for a revision the agent sent. */
export const PANE_POLL_MS = 400;

export const reviewTitle = (ws: string): string => `${paneTitle(ws, "diff")} (propose)`;

export interface ShowDeps {
  mux: Mux;
  self: string[];
}

/**
 * Shows the review pane in `ws`'s tab, in place of the diff. An error message when it could not; nothing to do when it is already open.
 */
export function showReview(ws: string, deps: ShowDeps = { mux: defaultMux(), self: selfCommand() }): string | undefined {
  const panes = deps.mux.listPanes();

  if (panes.some((p) => !p.exited && p.tab === ws && p.title === reviewTitle(ws))) return undefined;

  const column = findPane(panes, ws, "diff");

  if (column) return deps.mux.respawnPane(column.id, [...deps.self, "propose-ui", "--ws", ws, "--pane"]) ? undefined : "could not open the review in the diff column";

  const opened = deps.mux.newPane({
    anchor: deps.mux.ownPaneId() ?? findPane(panes, ws, "claude")?.id ?? "",
    direction: "right",
    title: reviewTitle(ws),
    cwd: existsSync(wsDir(ws)) ? wsDir(ws) : process.cwd(),
    command: [...deps.self, "propose-ui", "--ws", ws],
    closeOnExit: true,
    floating: true,
  });

  return opened ? undefined : `could not open the review pane: run \`overbridge propose-ui --ws ${ws}\` in a terminal`;
}

/**
 * Whose proposals these are: the workspace, else the orchestration tab, else one shared key, so an agent anywhere (a plain session, a
 * folder outside every workspace) can propose and the user can review it.
 */
export const proposeKey = (): string => currentWorkspace() ?? (process.env.OVERBRIDGE_TAB || "adhoc");

const gitRoot = (cwd: string): string | undefined => {
  const r = run(["git", "-C", cwd, "rev-parse", "--show-toplevel"], { timeoutMs: 10_000 });

  return r.ok ? r.stdout : undefined;
};

const readText = (path: string): string | undefined => {
  try {
    return readFileSync(path, "utf8");
  } catch {
    return undefined;
  }
};

/** The dependencies of `overbridge propose` in a workspace's agent. */
export const realDeps = (ws: string, cwd = process.cwd()): ProposeDeps => ({
  meta: metaDir(),
  ws,
  cwd,
  wsDir: existsSync(wsDir(ws)) ? wsDir(ws) : undefined,
  repoRoot: gitRoot,
  apply: (dir, diff, mode) => applyDiff(dir, diff, mode),
  readFile: readText,
  openReview: () => showReview(ws),
  alive: pidAlive,
  pid: process.pid,
  now: Date.now,
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
});

const tryType = (ws: string, text: string): boolean => {
  try {
    typeInto(ws, text);

    return true;
  } catch {
    return false;
  }
};

const enterTerminal = (meta: string, ws: string, onData: (data: string) => void): void => {
  updateBatch(meta, ws, (b) => ({ ...b, ui: process.pid }));
  process.stdout.write(ENTER_SCREEN);
  process.stdin.setRawMode(true);
  process.stdin.setEncoding("utf8");
  process.stdin.resume();
  process.stdin.on("data", onData);
};

const leaveTerminal = (onData: (data: string) => void): void => {
  process.stdin.off("data", onData);
  process.stdin.setRawMode(false);
  process.stdin.pause();
  process.stdout.write(LEAVE_SCREEN);
};

const clearUiPid = (meta: string, ws: string): void => {
  updateBatch(meta, ws, (b) => {
    const { ui: _ui, ...rest } = b;

    return rest;
  });
};

/** Runs a review action; a failure lands on the proposal as its error instead of closing the pane. */
const actOrRecord = (deps: ActDeps, id: number, rev: number, action: Parameters<typeof act>[3]): void => {
  try {
    act(deps, id, rev, action);
  } catch (e) {
    updateBatch(deps.meta, deps.ws, (b) => ({ ...b, proposals: b.proposals.map((q) => (q.id === id ? { ...q, error: e instanceof Error ? e.message : String(e) } : q)) }));
  }
};

/**
 * `overbridge propose-ui`: the review pane. `pane` is the tab's diff column, which goes back to the diff pane when the review closes;
 * otherwise the pane just exits. Returns when the user closes it.
 */
export async function reviewPane(ws: string, pane: boolean): Promise<void> {
  if (!process.stdin.isTTY || !process.stdout.isTTY) return;

  guardPane("propose-ui");

  const meta = metaDir();
  const painter = createPanePainter();
  let state: UiState = settle(initialUi(), readBatch(meta, ws));

  const size = () => ({ rows: process.stdout.rows || 24, cols: process.stdout.columns || 80 });
  const draw = () => painter.paint(frame(screen(state, readBatch(meta, ws), size()), size().rows, size().cols));

  let release: () => void = () => {};
  const closed = new Promise<void>((resolve) => (release = resolve));

  /** Gives the terminal to the editor and takes it back. */
  const suspend = <T>(f: () => T): T => {
    process.stdin.off("data", onData);
    process.stdin.setRawMode(false);
    process.stdout.write(LEAVE_SCREEN);

    try {
      return f();
    } finally {
      process.stdout.write(ENTER_SCREEN);
      process.stdin.setRawMode(true);
      process.stdin.on("data", onData);
      painter.invalidate();
    }
  };

  const deps: ActDeps = {
    meta,
    ws,
    apply: (dir, diff, mode) => applyDiff(dir, diff, mode),
    edit: (abs, line) => suspend(() => openEditor(abs, line)),
    alive: pidAlive,
    type: (text) => tryType(ws, text),
  };

  const onData = (data: string) => {
    for (const input of decodeViewerInput(data)) {
      const batch = readBatch(meta, ws);
      const p = currentOf(state, batch);

      // nothing pending: any key closes once everything is decided; while a revision is awaited only q does
      if (!p) {
        if (isDone(batch) || (input.kind === "key" && (input.key === "q" || input.key === "ctrl-c"))) release();

        continue;
      }

      const next = stepUi(state, input, { body: bodyOf(batch, p).length, height: bodyHeight(size().rows, p, batch) });

      state = next.state;

      if (next.action.kind === "quit") {
        release();

        return;
      }

      if (next.action.kind !== "none") {
        actOrRecord(deps, p.id, p.rev, next.action);

        state = settle(state, readBatch(meta, ws));
      }
    }

    draw();
  };

  enterTerminal(meta, ws, onData);
  onResize(process.stdout, draw, () => painter.invalidate());

  const timer = setInterval(() => {
    state = settle(state, readBatch(meta, ws));
    draw();
  }, PANE_POLL_MS);

  draw();
  await closed;

  clearInterval(timer);
  leaveTerminal(onData);
  clearUiPid(meta, ws);

  if (pane) {
    const { diffPane } = await import("./diff-pane");

    await diffPane(ws);
  }
}
