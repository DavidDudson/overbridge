import { AppStatus, closeBrowsers, stopApp } from "./apps";
import { CleanupCause } from "./cleanup-log";
import { landingTab } from "./next";
import { isOrchestrationTab, orchestrationRemoveMessage } from "./orchestration";
import { obBinary } from "./ob-child";
import { root } from "./paths";
import { defaultMux, type Mux } from "./mux";
import { entries, switchTab } from "./sidebar";
import { snapshotTop } from "./top";
import { errorMessage } from "./util";

/** How long the daemon (or the local fallback) may take to refuse or start a removal; the slow part runs in the worker. */
const BEGIN_TIMEOUT_MS = 30_000;

export interface RemovalDeps {
  mux: Mux;
  /** Ask `ob rm <ws> --begin --cause <cause>` (the `rm` action when obd is up, in-process otherwise) to refuse, mark and start the worker; returns the refusal. */
  begin: (ws: string, cause: CleanupCause) => string | undefined;
}

export const defaultDeps = (): RemovalDeps => ({
  mux: defaultMux(),
  begin: beginViaOb,
});

function beginViaOb(ws: string, cause: CleanupCause): string | undefined {
  try {
    const done = Bun.spawnSync({ cmd: [obBinary("overbridge rm"), "rm", ws, "--begin", "--cause", cause], cwd: root(), env: process.env, stdin: "ignore", stdout: "pipe", stderr: "pipe", timeout: BEGIN_TIMEOUT_MS, killSignal: "SIGKILL" });

    if (done.exitCode === 0) return undefined;

    if (done.exitCode === null) return `${ws}: obd did not answer in time; the removal may still be under way`;
    const said = refusalOf(done.stderr.toString() || done.stdout.toString());

    // another frontend (or the sweep) began it first: the workspace is going either way
    return said.endsWith(ALREADY_REMOVING) ? undefined : said || `could not start the removal of ${ws}`;
  } catch (e) {
    return `could not start the removal of ${ws}: ${errorMessage(e)}`;
  }
}

const ALREADY_REMOVING = "is already being removed";

/** The words after `overbridge: ` that the CLI prints for a refusal. */
const refusalOf = (text: string) => text.trim().replace(/^overbridge: /, "");

/**
 * When `beginRemoval` moves the user to another tab. `Always` suits Cleanup, pressed from the workspace's own tab.
 * `IfFocused` suits a removal the user didn't start, which must not pull them off the tab they are on.
 */
export const Landing = { Always: "always", IfFocused: "if-focused" } as const;

export type Landing = (typeof Landing)[keyof typeof Landing];

/**
 * Remove `ws` without making the user wait. obd owns the removal (`rm --begin`: it refuses at once when git holds unsaved work, marks
 * the workspace removing and starts the worker); this pane only moves the user to the landing tab and closes `ws`'s tab. `previous` is the
 * tab the user came from, when known; `cause` is what the cleanup log credits, the Cleanup button unless set. `CleanupCause.Kill` skips
 * every unsaved-work check and discards that work. Returns a refusal message, or undefined once the removal is under way.
 */
export function beginRemoval(ws: string, opts: { previous?: string; landing?: Landing; cause?: CleanupCause; deps?: RemovalDeps } = {}): string | undefined {
  if (isOrchestrationTab(ws)) {
    return orchestrationRemoveMessage(ws);
  }

  const deps = opts.deps ?? defaultDeps();
  const list = deps.mux.inSession() ? entries() : [];
  const refusal = deps.begin(ws, opts.cause ?? CleanupCause.Cleanup);

  if (refusal !== undefined) return refusal;

  if (deps.mux.inSession()) {
    const switchAway = opts.landing !== Landing.IfFocused || deps.mux.currentTab() === ws;
    leaveTab(ws, switchAway ? landingTab(list, ws, opts.previous) : undefined, deps.mux);
  }

  return undefined;
}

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
