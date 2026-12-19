import type { Mux, MuxPane } from "./mux";
import { EXPLORE_TAB } from "./orchestration";
import { worktreePath } from "./paths";

/**
 * The @explore tab: a detached checkout of each repo's default branch at `<root>/@explore/<repo>`, to run its apps and
 * open it in the editor without claiming anything. `overbridge explore sync` (Rust, `crates/ob-work/src/explore_sync.rs`) moves it only when that loses no local work.
 * The repo list and the panel and terminal panes it opens beside it are Rust (`crates/ob-explore`); what is left here is the panel's own terminal button.
 */

/** How often the chosen repo's checkout is fast-forwarded while its tab is focused. */
export const SYNC_MS = 5 * 60_000;

export const exploreDir = (repo: string) => worktreePath(EXPLORE_TAB, repo);

/** `run` with at most one call per key in flight: a call while one runs gets its promise, a later call starts anew. */
export function singleFlight<V>(run: (key: string) => Promise<V>): (key: string) => Promise<V> {
  const inFlight = new Map<string, Promise<V>>();

  return (key) => {
    const running = inFlight.get(key);

    if (running) return running;

    const started = run(key).finally(() => inFlight.delete(key));
    inFlight.set(key, started);

    return started;
  };
}

const TERMINAL_PREFIX = `${EXPLORE_TAB} · terminal · `;

const terminalTitle = (repo: string) => `${TERMINAL_PREFIX}${repo}`;

const terminalsIn = (panes: MuxPane[]) => panes.filter((p) => !p.exited && p.tab === EXPLORE_TAB && p.title.startsWith(TERMINAL_PREFIX));

export interface TerminalDeps {
  mux: Mux;
  self: string[];
}

/** Open `repo`'s terminal under this process's own pane; returns what failed, for the panel. */
function openTerminal(repo: string, deps: TerminalDeps): string | undefined {
  const anchor = deps.mux.ownPaneId();

  if (!anchor) {
    return "could not find this pane to open the terminal under";
  }

  const opened = deps.mux.newPane({ anchor, direction: "down", title: terminalTitle(repo), cwd: exploreDir(repo), command: [...deps.self, "explore", "shell", repo], closeOnExit: true });

  return opened ? undefined : "could not open the terminal";
}

/** Leave one terminal open, on `repo`: another repo's is closed, a missing one opened. */
export function showTerminal(repo: string, deps: TerminalDeps): string | undefined {
  const open = terminalsIn(deps.mux.listPanes());

  for (const p of open.filter((p) => p.title !== terminalTitle(repo))) deps.mux.closePane(p.id);

  return open.some((p) => p.title === terminalTitle(repo)) ? undefined : openTerminal(repo, deps);
}

/** The terminal button: close `repo`'s terminal when open, else open it. */
export function toggleTerminal(repo: string, deps: TerminalDeps): string | undefined {
  const open = terminalsIn(deps.mux.listPanes()).filter((p) => p.title === terminalTitle(repo));

  if (!open.length) return openTerminal(repo, deps);

  for (const p of open) deps.mux.closePane(p.id);

  return undefined;
}
