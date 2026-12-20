import { bounded, TIMED_OUT_CODE } from "./bounded";
import { timeoutMs } from "./timeouts";
import { readFileSync } from "node:fs";
import { createPanePainter, guardPane } from "./pane-paint";
import { onResize } from "./frame-budget";
import { reportError } from "./engine-error";
import { AppStatus, logPath, openBrowser, readRecord, waitReady } from "./apps";
import { requireWs } from "./commands";
import { selfCommand } from "./paths";
import { childError, type Finished, spawnAsync } from "./child";
import { runAction } from "./lifecycle-actions";
import { serverRefresh } from "./server-client";
import { beginRemoval } from "./remove";
import { forwardApp, forwardPr, forwardReadyStack, type Outcome } from "./pane-actions";
import { slugOfDir } from "./repo-slug";
import { ALT_COMMANDS, type ActDeps, activate, applyOptimistic, type PaneKind, type PrChange, type PrInfo, type Button, CLEANUP_ARM_MS, hit, layoutTop, openTarget, paintTop, pressCleanup, refreshTop, snapshotTop, type TopApp, type TopScope, type TopSnapshot, topRowsNeeded } from "./top";
import { TOP_ROWS } from "./pane-widths";
import { defaultMux } from "./mux";
import { watchPresses } from "./top-press";
import { ENTER_SCREEN, LEAVE_SCREEN } from "./term";
import { errorMessage, log, spawnCwd } from "./util";
import { subscribeEvents } from "./events-client";
import { isFocused, readView, shouldPoll } from "./mux-view";

const POLL_MS = 2_000;
const REFRESH_MS = 60_000;
const READY_TIMEOUT_MS = 60_000;

const ESC = "\x1b";

/** `overbridge top refresh [--ws] [--force]`: update the cache the panel reads; `force` reruns button `status` commands. */
export function topRefresh(wsOpt?: string, force = false) {
  const cache = refreshTop(requireWs(wsOpt), { force });

  if (cache.message) log(cache.message);
}

const lastLine = (path: string): string => {
  try {
    return readFileSync(path, "utf8").trimEnd().split("\n").pop() ?? "";
  } catch {
    return "no log yet";
  }
};

/** A panel over something other than a workspace (the @explore tab): no PR cache to refresh, its own scope and panes. */
export interface PanelOptions {
  /** The name apps and the cache are kept under. */
  name: string;
  scope: TopScope;
  /** Label of the button that leaves the panel; unset, the panel has none. */
  back?: string;
  pane: (pane: PaneKind) => string | undefined;
  /** Shown on the message row when the panel opens. */
  message?: string;
  /** Called once with a function that puts a message on the message row, for work that finishes later. */
  onMessage?: (show: (message: string) => void) => void;
}

/** How a panel ended: its back button, or `q` / Ctrl-C. */
export const PanelExit = { Back: "back", Quit: "quit" } as const;

export type PanelExit = (typeof PanelExit)[keyof typeof PanelExit];

type TopFrame = ReturnType<typeof layoutTop>;

const snapshotOf = async (ws: string, panel: PanelOptions | undefined): Promise<TopSnapshot> => {
  const s = await snapshotTop(ws, process.env, panel?.scope);

  return panel?.back === undefined ? s : { ...s, back: panel.back };
};

const snapUrl = (app: TopApp) => {
  const port = app.port ?? "";

  return app.spec.ready?.kind === "http" ? app.spec.ready.url.replaceAll("{port}", String(port)) : "";
};

const CURSOR_RIGHT = new Set([`${ESC}[C`, "l", "\t"]);
const CURSOR_LEFT = new Set([`${ESC}[D`, "h", `${ESC}[Z`]);

/** Where a cursor over `count` buttons goes on `key`; undefined when the key does not move it. */
function cursorAfter(key: string, cursor: number, count: number): number | undefined {
  if (CURSOR_RIGHT.has(key)) return count ? (cursor + 1) % count : 0;

  if (CURSOR_LEFT.has(key)) return count ? (cursor + count - 1) % count : 0;

  return undefined;
}

/** Runs a button's `run` command detached, with its env on top of ours. */
function runDetached(command: string, dir: string, env: Record<string, string>): void {
  Bun.spawn({ cmd: ["sh", "-c", command], cwd: dir, env: { ...process.env, ...env }, stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true }).unref();
}

/** Starts `cmd` detached, through its alternative when only that is installed. */
function spawnDetached(cmd: string[]): void {
  const head = cmd[0]!;
  const alt = ALT_COMMANDS[head];
  const resolved = !Bun.which(head) && alt && Bun.which(alt) ? [alt, ...cmd.slice(1)] : cmd;
  Bun.spawn({ cmd: resolved, cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true }).unref();
}

/** The state and terminal handling of one `topPanel`. */
class TopSession {
  readonly ws: string;
  readonly panel: PanelOptions | undefined;
  snap: TopSnapshot;
  frame: TopFrame;
  cursor = 0;
  note: string | undefined;
  /** Set once the panel quits, so a reload still in flight draws nothing over what comes next. */
  hasLeft = false;
  leave: (exit: PanelExit) => void = () => {};
  stopPress = () => {};
  armedAt: number | undefined;
  readonly mergeArmed = new Map<number, number>();
  /** Set when a press started a PR action, so `act` leaves the redraw to the answer. */
  holdsReload = false;
  private panePressing = false;
  readonly mux = defaultMux();
  // a workspace's top pane grows to show every level of its work item; the @explore panel keeps its layout's height
  readonly ownPaneId: string | undefined;
  wantedRows: number | undefined;
  readonly painter = createPanePainter();
  lastReloadAtMs = 0;
  lastRefreshAtMs = 0;
  liveEvents = () => false;
  readonly deps: ActDeps;

  constructor(ws: string, panel: PanelOptions | undefined, snap: TopSnapshot) {
    this.ws = ws;
    this.panel = panel;
    this.snap = snap;
    this.frame = layoutTop(snap, process.stdout.columns ?? 80, process.stdout.rows ?? 0);
    this.ownPaneId = panel ? undefined : this.mux.ownPaneId();
    this.deps = this.actDeps();
  }

  private actDeps(): ActDeps {
    const { ws } = this;

    return {
      open: openBrowser,
      run: (command, dir, env) => {
        try {
          runDetached(command, dir, env);
        } catch (e) {
          reportError("panes", e, { what: "run button command" });
          this.note = errorMessage(e);
        }
      },
      spawn: (cmd) => {
        try {
          spawnDetached(cmd);
        } catch {
          this.note = `${cmd[0]} is not installed`;
        }
      },
      start: (app: TopApp) => {
        void forwardApp("start", ws, app.repo, app.spec.id).then((done) => {
          this.finish(done, false);
          const record = done.ok ? readRecord(ws, app.repo, app.spec.id) : undefined;

          if (record && app.spec.ready) {
            void waitReady(app.spec, record, READY_TIMEOUT_MS).then((ok) => {
              if (ok && app.spec.open) openBrowser(snapUrl(app));
            });
          }
        });
      },
      stop: (app: TopApp) => void forwardApp("stop", ws, app.repo, app.spec.id).then((done) => this.finish(done, false)),
      pane: (pane) => (this.panel ? this.panel.pane(pane) : this.pressPane(pane)),
      back: () => {
        this.leave(PanelExit.Back);

        return undefined;
      },
      ready: (pr, ready) => {
        // the daemon has no action that turns a PR back to draft
        if (!ready) return "back to draft is not available from the panel yet";

        return this.actOnPr("ready", pr);
      },
      merge: (pr) => this.pressMerge(pr),
      cleanup: () => {
        const press = pressCleanup(this.armedAt, Date.now());
        this.armedAt = press.armedAt;

        return press.confirmed ? (beginRemoval(ws) ?? `removing ${ws}…`) : `press Cleanup again within ${CLEANUP_ARM_MS / 1000}s to wipe ${ws}`;
      },
    };
  }

  /** Ask the daemon to press the pane button; the message row shows a refusal, and the multiplexer shows the pane. */
  private pressPane(pane: PaneKind): string | undefined {
    // a second press while one is in flight would read the same panes and open or close twice
    if (this.panePressing) return undefined;
    this.panePressing = true;
    const ws = this.ws;
    const local = () => spawnAsync([...selfCommand(), "layout", "pane", ws, pane]);

    void runAction("layout-pane", { workspace: ws, pane }, local)
      .catch((cause: unknown): Finished => ({ code: -1, stderr: `could not press ${pane}: ${errorMessage(cause)}` }))
      .then((done) => {
        this.panePressing = false;

        if (done.code !== 0 && !this.hasLeft) {
          this.note = childError(`layout pane ${pane}`, done);
          this.draw();
        }
      });

    return undefined;
  }

  private pressMerge(pr: Parameters<ActDeps["merge"]>[0]) {
    // the daemon merges one PR; a stack merges in order from its bottom, which a press on one layer must not start
    if (pr.stack.length > 1) return "a stacked PR: merge it from gh stack, the panel merges single PRs only";

    const press = pressCleanup(this.mergeArmed.get(pr.number), Date.now());

    if (press.armedAt === undefined) this.mergeArmed.delete(pr.number);
    else this.mergeArmed.set(pr.number, press.armedAt);

    return press.confirmed ? this.actOnPr("merge", pr) : `press Merge again within ${CLEANUP_ARM_MS / 1000}s to merge PR #${pr.number}`;
  }

  /** Ask the daemon to act on the PR; the message row shows the answer, and the refetch that follows corrects the optimistic paint. */
  private actOnPr(verb: "ready" | "merge", pr: PrInfo): string {
    const slug = slugOfDir(pr.dir);

    if (!slug) return `PR #${pr.number}: no repo to act on`;

    this.showNow(verb === "ready" ? { kind: "ready", pr, ready: true } : { kind: "merge", pr });
    const done = verb === "ready" && pr.stack.length > 1 ? forwardReadyStack(slug, pr.stack, pr) : forwardPr(verb, `${slug}#${pr.number}`, pr.head);
    void done.then((outcome) => this.finish(outcome, true));
    this.holdsReload = true;

    return verb === "ready" ? `marking PR #${pr.number} ready…` : `merging PR #${pr.number}…`;
  }

  /** An action ended: show what it said, and read the state it changed (a PR action is never answered from the cache). */
  private finish(done: Outcome, prChanged: boolean) {
    if (this.hasLeft) return;
    this.note = done.message;

    if (prChanged) this.forceRefresh(done.message);
    else void this.reload();
  }

  /** Paint the expected result before the daemon answers; the refetch that follows corrects it if the action failed. */
  private showNow(change: PrChange) {
    this.snap = applyOptimistic(this.snap, change);
    this.draw();
  }

  /** Tell the multiplexer how many rows the panel needs; `fitHeights` sets the height, and the agent pane below keeps the rest. */
  private fitHeight(shown: TopSnapshot) {
    if (!this.ownPaneId) return;
    const needed = Math.max(TOP_ROWS, topRowsNeeded(shown, process.stdout.columns ?? 80));

    if (needed === this.wantedRows) return;

    // remembered only once it took, so a call that could not (no client attached yet) is made again by the next draw
    if (this.mux.setPaneRows(this.ownPaneId, needed) && this.mux.fitHeights()) this.wantedRows = needed;
  }

  readonly draw = () => {
    if (this.hasLeft) return;
    const shown: TopSnapshot = { ...this.snap };

    if (this.note) shown.message = this.note;
    this.frame = layoutTop(shown, process.stdout.columns ?? 80, process.stdout.rows ?? 0);
    this.painter.paint(paintTop(this.frame, this.cursor));
    this.fitHeight(shown);
  };

  private async reload() {
    this.lastReloadAtMs = Date.now();
    this.snap = await snapshotOf(this.ws, this.panel);
    this.cursor = Math.min(this.cursor, Math.max(0, this.frame.placed.length - 1));
    this.draw();
  }

  /** Rebuild the cache and redraw; `keep` is a message (an action's result) to leave on the message row afterwards. */
  private refresh(keep?: string, force = false) {
    this.lastRefreshAtMs = Date.now();

    if (this.panel) {
      this.note = keep;

      return void this.reload();
    }

    this.note = keep ?? "refreshing…";
    this.draw();
    void this.rebuildCache(keep, force);
  }

  private async rebuildCache(keep: string | undefined, force: boolean) {
    // through the server when it is up; otherwise a child process rebuilds the cache
    const served = await serverRefresh(this.ws, { force });
    let timedOut = false;

    if (!served) {
      const child = Bun.spawn({ cmd: [...selfCommand(), "top", "refresh", "--ws", this.ws, ...(force ? ["--force"] : [])], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });
      timedOut = (await bounded(child, timeoutMs("refresh"))) === TIMED_OUT_CODE;
    }

    this.note = served?.error ? `refresh failed: ${served.error}` : timedOut ? "refresh timed out" : keep;
    await this.reload();
  }

  /** A refresh that must show a change just made (a PR action, the `r` key): never answered from the cache. */
  private forceRefresh(keep?: string) {
    this.refresh(keep, true);
  }

  private current(): Button | undefined {
    return this.frame.placed[this.cursor]?.button;
  }

  private async act(button: Button | undefined) {
    if (!button) return;
    this.holdsReload = false;
    this.note = activate(button, this.deps) ?? this.note;

    // a PR action in flight repaints when the daemon answers; a reload now would put the old state back over the optimistic paint
    if (this.holdsReload) return;
    await Bun.sleep(150);
    await this.reload();
  }

  private openCurrent() {
    const button = this.current();
    const url = button && openTarget(button);

    if (url) openBrowser(url);
    else this.note = "select a running app to open it";
  }

  private showLog() {
    const a = this.current()?.action;
    this.note = a?.kind === "app" && a.app.status !== AppStatus.Stopped ? `${logPath(this.ws, a.app.repo, a.app.spec.id)}: ${lastLine(logPath(this.ws, a.app.repo, a.app.spec.id))}` : "select an app to see its log";
  }

  /** One key, from the terminal or from `overbridge top press`. */
  readonly onKey = (key: string) => {
    this.note = undefined;

    if (key === "q" || key === "\x03") return this.leave(PanelExit.Quit);
    const byKey = key.length === 1 ? this.frame.placed.findIndex((p) => p.button.key === key) : -1;

    if (byKey >= 0) {
      this.cursor = byKey;

      return void this.act(this.current());
    }

    const moved = cursorAfter(key, this.cursor, this.frame.placed.length);

    if (moved !== undefined) this.cursor = moved;
    else if (key === "\r" || key === " ") return void this.act(this.current());
    else if (key === "r") return this.forceRefresh();
    else if (key === "o") this.openCurrent();
    else if (key === "L") this.showLog();

    this.draw();
  };

  private readonly onData = (buf: Buffer | string) => {
    const key = buf.toString();
    const mouse = /^\x1b\[<(\d+);(\d+);(\d+)([Mm])/.exec(key);

    if (!mouse) return this.onKey(key);

    // left-button press only
    const i = mouse[1] === "0" && mouse[4] === "M" ? hit(this.frame, Number(mouse[2]) - 1, Number(mouse[3]) - 1) : undefined;

    if (i !== undefined) {
      this.cursor = i;
      void this.act(this.current());
    }
  };

  /** Takes the terminal; resolves when the panel is left. */
  private listen(): Promise<PanelExit> {
    return new Promise<PanelExit>((resolve) => {
      this.leave = (exit: PanelExit = PanelExit.Quit) => {
        this.hasLeft = true;
        this.stopPress();
        // a caller may draw in this process next, so the panel stops listening to the terminal before it resolves
        process.stdin.removeAllListeners("data");
        process.stdout.removeAllListeners("resize");
        process.stdout.write(LEAVE_SCREEN);
        process.stdin.setRawMode(false);
        resolve(exit);
      };

      process.stdout.write(ENTER_SCREEN);
      this.painter.invalidate();
      process.stdin.setRawMode(true);
      process.stdin.resume();

      // a chord bound in the multiplexer presses a button through here, while Claude has the keyboard
      this.stopPress = watchPresses(this.ws, this.onKey);

      process.stdin.on("data", this.onData);
      onResize(process.stdout, this.draw, () => this.painter.invalidate());
    });
  }

  // a hidden tab's panel reloads only every HIDDEN_POLL_MS and leaves the git and gh refresh until its tab is focused
  private readonly tick = () => {
    const view = readView();
    const nowMs = Date.now();

    if (isFocused(this.ws, view) && nowMs - this.lastRefreshAtMs >= REFRESH_MS) {
      this.refresh();
    } else if (shouldPoll(this.ws, view, this.lastReloadAtMs, nowMs, this.liveEvents())) {
      void this.reload();
    }
  };

  async run(): Promise<PanelExit> {
    const done = this.listen();

    this.draw();

    const poll = setInterval(this.tick, POLL_MS);

    // the server says when this workspace's cache changed, so the panel reloads at once and a hidden one stops polling
    const events = subscribeEvents({
      onChange: (key) => {
        if (key === `top:${this.ws}`) void this.reload();
      },
      onReload: () => void this.reload(),
      onConnection: (up) => {
        if (up) void this.reload();
      },
    });

    this.liveEvents = events.live;
    this.refresh(this.panel?.message);

    this.panel?.onMessage?.((message) => {
      this.note = message;
      this.draw();
    });

    const exit = await done;
    clearInterval(poll);
    events.stop();

    return exit;
  }
}

/**
 * `overbridge top [--ws]`: the interactive panel. Mouse click or Enter activates a button,
 * arrows/Tab move the cursor, `o` opens a running app, `L` shows its log, `r` refreshes, `q` quits.
 * With `panel` it draws that scope instead and never refreshes the PR cache; `b` (or its button) leaves.
 */
export async function topPanel(wsOpt?: string, panel?: PanelOptions): Promise<PanelExit> {
  guardPane("top");

  const ws = panel ? panel.name : requireWs(wsOpt);

  if (!process.stdin.isTTY) throw new Error("overbridge top needs a terminal");

  return new TopSession(ws, panel, await snapshotOf(ws, panel)).run();
}
