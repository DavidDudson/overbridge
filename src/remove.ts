import { closeSync, mkdirSync, openSync } from "node:fs";
import { join } from "node:path";
import { AppStatus, closeBrowsers, stopApp } from "./apps";
import { CleanupCause } from "./cleanup-log";
import { landingTab } from "./next";
import { isOrchestrationTab, orchestrationRemoveMessage } from "./orchestration";
import { obBinary } from "./ob-child";
import { metaDir, root } from "./paths";
import { defaultMux, type Mux } from "./mux";
import { entries, switchTab } from "./sidebar";
import { pressKey, serverAction } from "./server-net";
import { getWorkspace, isRemoving, readState, withState } from "./state";
import { noUnsavedWork, snapshotTop } from "./top";
import { errorMessage } from "./util";

const removeLogPath = (ws: string) => join(metaDir(), "remove", `${ws}.log`);

export interface RemovalDeps {
  mux: Mux;
  /** Start the background worker for `ws` (`ob rm <ws> --background-finish`, which the Rust CLI serves), detached so it outlives this tab; returns its pid. */
  spawnWorker: (ws: string) => number;
}

export const defaultDeps = (): RemovalDeps => ({
  mux: defaultMux(),
  spawnWorker: spawnFinishWorker,
});

function spawnFinishWorker(ws: string): number {
  mkdirSync(join(metaDir(), "remove"), { recursive: true });
  const logFd = openSync(removeLogPath(ws), "w");

  try {
    const proc = Bun.spawn({
      cmd: [obBinary("overbridge rm"), "rm", ws, "--background-finish"],
      cwd: root(),
      stdin: "ignore",
      stdout: logFd,
      stderr: logFd,
      detached: true,
    });

    proc.unref();

    return proc.pid;
  } finally {
    closeSync(logFd);
  }
}

/**
 * When `beginRemoval` moves the user to another tab. `Always` suits Cleanup, pressed from the workspace's own tab.
 * `IfFocused` suits a removal the user didn't start, which must not pull them off the tab they are on.
 */
export const Landing = { Always: "always", IfFocused: "if-focused" } as const;

export type Landing = (typeof Landing)[keyof typeof Landing];

/**
 * Remove `ws` without making the user wait: refuse at once when git holds unsaved work, otherwise mark it
 * removing (every sidebar hides it), start the worker that does the slow part, switch to the landing tab
 * and close `ws`'s tab. `previous` is the tab the user came from, when known; `cause` is what the cleanup log
 * credits, the Cleanup button unless set. `CleanupCause.Kill` skips every unsaved-work check and discards that work. Returns a refusal message,
 * or undefined once the removal is under way.
 */
export function beginRemoval(ws: string, opts: { previous?: string; landing?: Landing; cause?: CleanupCause; deps?: RemovalDeps } = {}): string | undefined {
  if (isOrchestrationTab(ws)) {
    return orchestrationRemoveMessage(ws);
  }

  const deps = opts.deps ?? defaultDeps();
  const alreadyRemoving = `${ws} is already being removed`;

  if (isRemoving(getWorkspace(readState(), ws))) {
    return alreadyRemoving;
  }

  if (!isKill(opts.cause) && !noUnsavedWork(ws)) {
    return `${ws} has uncommitted changes or unpushed commits; not removing`;
  }

  const list = deps.mux.inSession() ? entries() : [];

  // several sidebars can start the same automatic removal at once, so the check and the mark share one lock
  const claimed = withState((s) => {
    const current = getWorkspace(s, ws);

    if (isRemoving(current)) {
      return false;
    }

    const { removeError: _, removeErrorAt: __, ...rest } = current;
    s.workspaces[ws] = { ...rest, removing: { since: new Date().toISOString(), cause: opts.cause ?? CleanupCause.Cleanup } };

    return true;
  });

  if (!claimed) {
    return alreadyRemoving;
  }

  let pid: number;

  try {
    pid = deps.spawnWorker(ws);
  } catch (e) {
    // no worker means nothing would ever finish the removal, so the mark must not hide the workspace
    withState((s) => {
      const current = s.workspaces[ws];

      if (current?.removing) {
        const { removing: _, ...rest } = current;
        s.workspaces[ws] = rest;
      }
    });

    return `could not start the removal worker for ${ws}: ${errorMessage(e)}`;
  }

  withState((s) => {
    const current = s.workspaces[ws];

    if (current?.removing) {
      s.workspaces[ws] = { ...current, removing: { ...current.removing, pid } };
    }
  });

  if (deps.mux.inSession()) {
    const switchAway = opts.landing !== Landing.IfFocused || deps.mux.currentTab() === ws;
    leaveTab(ws, switchAway ? landingTab(list, ws, opts.previous) : undefined, deps.mux);
  }

  return undefined;
}

/** A kill removes the workspace whatever its git or PR state, so nothing checks for unsaved work. */
const isKill = (cause: CleanupCause | undefined) => cause === CleanupCause.Kill;

/** Switch to `landing` first, then close `ws`'s tab by id, so the close never depends on which tab has focus. */
export function leaveTab(ws: string, landing: string | undefined, mux: Mux) {
  if (landing !== undefined) {
    switchTab(landing, mux);
  }

  mux.closeTab(ws);
}

/** Stop every app of `ws` that is running or starting. */
export async function stopApps(ws: string): Promise<void> {
  const { apps } = await snapshotTop(ws);
  apps
    .filter((app) => app.status === AppStatus.Running || app.status === AppStatus.Starting)
    .forEach((app) => stopApp(ws, app.repo, app.spec, app.repoDir));
  closeBrowsers(ws);
}

/**
 * Start removing `ws` through the daemon's `workspace.rm` action, so the sidebar's kill key, the Cleanup button and the GUI's remove all take
 * one path. Resolves why it refused, or undefined once the removal is under way. The daemon not taking the action (none running,
 * `actions.enabled` off) runs `beginRemoval` here as before; a removal the daemon ran and refused is not repeated.
 * The key names the workspace and the cause, so two frontends that press it for the same workspace start one removal.
 */
export async function requestRemoval(ws: string, opts: { previous?: string; landing?: Landing; cause?: CleanupCause; sock?: string } = {}): Promise<string | undefined> {
  const args = {
    ws,
    ...(opts.cause ? { cause: opts.cause } : {}),
    ...(opts.landing === Landing.IfFocused ? { ifFocused: true } : {}),
    ...(opts.previous ? { previous: opts.previous } : {}),
  };
  const done = await serverAction("workspace.rm", args, pressKey(["rm", ws, opts.cause ?? "cleanup"]), { sock: opts.sock, start: opts.sock === undefined });

  if (!done) return beginRemoval(ws, opts);

  return done.status === "done" ? undefined : firstLine(done.output || done.error || `could not remove ${ws}`);
}

const firstLine = (text: string) => text.trim().split("\n")[0] ?? text;
