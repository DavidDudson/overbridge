import { Action, Keyset, legendOf } from "./keys";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { getRepo, loadRepos } from "./config";
import * as git from "./git";
import { isJsonObject, isJsonString, type JsonValue } from "./json";
import type { Mux, MuxPane, NewPane } from "./mux";
import { EXPLORE_TAB } from "./orchestration";
import { metaDir, worktreePath } from "./paths";
import { dim, fit, inverse } from "./term";
import { run } from "./util";

/**
 * The @explore tab: a detached checkout of each repo's default branch at `<root>/@explore/<repo>`, to run its apps and
 * open it in the editor without claiming anything. `syncPlan` moves it only when that loses no local work.
 * The tab is split like the diff viewer: the repo list on the left, and beside it the chosen repo's panel with its
 * terminal below.
 */

/** How often the repo list redraws while its tab is focused, so its open marker follows the panel. */
export const LIST_POLL_MS = 2_000;

/** How often the chosen repo's checkout is fast-forwarded while its tab is focused. */
export const SYNC_MS = 5 * 60_000;

export const exploreDir = (repo: string) => worktreePath(EXPLORE_TAB, repo);

const selectedFile = () => join(metaDir(), "explore.json");

/** The repo picked last, so a restarted pane opens on it. */
export function readSelected(): string | undefined {
  try {
    const raw: JsonValue = JSON.parse(readFileSync(selectedFile(), "utf8"));

    return isJsonObject(raw) && isJsonString(raw.repo) ? raw.repo : undefined;
  } catch {
    return undefined;
  }
}

export function writeSelected(repo: string) {
  mkdirSync(dirname(selectedFile()), { recursive: true });
  writeFileSync(selectedFile(), `${JSON.stringify({ repo })}\n`);
}

export const exploreRepos = (): string[] => Object.keys(loadRepos()).sort();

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

export interface SyncFacts {
  exists: boolean;
  /** Tracked files changed. Untracked files don't count: checking out the tip keeps them. */
  dirty: boolean;
  /** HEAD is already in the default branch's history, so moving to its tip loses nothing. */
  onDefaultBranch: boolean;
}

export const SyncStep = { Add: "add", Move: "move", KeepDirty: "keep-dirty", KeepAhead: "keep-ahead" } as const;

export type SyncStep = (typeof SyncStep)[keyof typeof SyncStep];

/** What a sync does: add a missing checkout, move a clean one to the tip, and leave local edits or commits alone. */
export function syncPlan(f: SyncFacts): SyncStep {
  if (!f.exists) return SyncStep.Add;

  if (f.dirty) return SyncStep.KeepDirty;

  return f.onDefaultBranch ? SyncStep.Move : SyncStep.KeepAhead;
}

const trackedDirty = (dir: string) => run(["git", "-C", dir, "status", "--porcelain", "--untracked-files=no"]).stdout.trim() !== "";

/** Bring `repo`'s explore checkout to the tip of its default branch. Returns a message for the panel, or undefined. */
export function syncExplore(repo: string): string | undefined {
  const spec = getRepo(repo);
  const dir = exploreDir(repo);
  const exists = existsSync(dir);

  if (exists) git.fetch(spec);

  const tip = `origin/${git.defaultBranch(spec)}`;

  const facts: SyncFacts = exists
    ? { exists, dirty: trackedDirty(dir), onDefaultBranch: run(["git", "-C", dir, "merge-base", "--is-ancestor", "HEAD", tip]).ok }
    : { exists, dirty: false, onDefaultBranch: true };

  switch (syncPlan(facts)) {
    case SyncStep.Add:
      mkdirSync(dirname(dir), { recursive: true });
      git.addWorktree(spec, dir);

      return undefined;
    case SyncStep.Move: {
      // git overwrites ignored files by default; a local ignored file the tip adds is the user's to keep
      const moved = run(["git", "-C", dir, "checkout", "--quiet", "--no-overwrite-ignore", "--detach", tip]);

      return moved.ok ? undefined : `${repo}: could not move to ${tip}: ${moved.stderr.trim()}`;
    }

    case SyncStep.KeepDirty:
      return `${repo} has local changes; left where it is`;
    case SyncStep.KeepAhead:
      return `${repo} has commits not on ${tip}; left where it is`;
  }
}

/** What follows the tab name in an explore pane's title, before the repo. */
const PaneKind = { Terminal: "terminal", Panel: "panel" } as const;

type PaneKind = (typeof PaneKind)[keyof typeof PaneKind];

const titlePrefix = (kind: PaneKind) => `${EXPLORE_TAB} · ${kind} · `;

const paneTitle = (kind: PaneKind, repo: string) => `${titlePrefix(kind)}${repo}`;

const explorePanes = (panes: MuxPane[], kind: PaneKind) => panes.filter((p) => !p.exited && p.tab === EXPLORE_TAB && p.title.startsWith(titlePrefix(kind)));

export const terminalTitle = (repo: string) => paneTitle(PaneKind.Terminal, repo);

export const panelTitle = (repo: string) => paneTitle(PaneKind.Panel, repo);

const terminalsIn = (panes: MuxPane[]) => explorePanes(panes, PaneKind.Terminal);

const panelsIn = (panes: MuxPane[]) => explorePanes(panes, PaneKind.Panel);

/** The panel's share of the tab beside the repo list. */
export const PANEL_SIZE = "75%";

/** The repo whose panel is open beside the list, if one is. */
export function openPanelRepo(panes: MuxPane[]): string | undefined {
  const open = panelsIn(panes)[0];

  return open ? open.title.slice(titlePrefix(PaneKind.Panel).length) : undefined;
}

export interface TerminalDeps {
  mux: Mux;
  self: string[];
}

interface PaneSpec {
  direction: NewPane["direction"];
  /** Where the pane sits from this one, for the error when it cannot open. */
  place: string;
  size?: string;
  /** The `overbridge explore` subcommand the pane runs. */
  subcommand: string;
}

const PANE_SPECS: Record<PaneKind, PaneSpec> = {
  [PaneKind.Terminal]: { direction: "down", place: "under", subcommand: "shell" },
  [PaneKind.Panel]: { direction: "right", place: "beside", size: PANEL_SIZE, subcommand: "panel" },
};

/** Open `repo`'s explore pane of `kind` from this process's own pane; returns what failed, for the panel. */
function openExplorePane(repo: string, kind: PaneKind, deps: TerminalDeps): string | undefined {
  const spec = PANE_SPECS[kind];
  const anchor = deps.mux.ownPaneId();

  if (!anchor) {
    return `could not find this pane to open the ${kind} ${spec.place}`;
  }

  const pane: NewPane = {
    anchor,
    direction: spec.direction,
    title: paneTitle(kind, repo),
    cwd: exploreDir(repo),
    command: [...deps.self, "explore", spec.subcommand, repo],
    closeOnExit: true,
  };

  if (spec.size) {
    pane.size = spec.size;
  }

  return deps.mux.newPane(pane) ? undefined : `could not open the ${kind}`;
}

const openTerminal = (repo: string, deps: TerminalDeps) => openExplorePane(repo, PaneKind.Terminal, deps);

/**
 * Leave one panel open beside the list, on `repo`: another repo's panel and terminal are closed, a missing panel opened.
 * A missing panel takes the terminals with it, so the new one opens its own below itself, not beside a stray one.
 */
export function showPanel(repo: string, deps: TerminalDeps): string | undefined {
  const panes = deps.mux.listPanes();
  const panels = panelsIn(panes);
  const isOpen = panels.some((p) => p.title === panelTitle(repo));
  const staleTerminals = terminalsIn(panes).filter((p) => !isOpen || p.title !== terminalTitle(repo));

  for (const p of [...panels.filter((p) => p.title !== panelTitle(repo)), ...staleTerminals]) deps.mux.closePane(p.id);

  if (isOpen) {
    return undefined;
  }

  return openExplorePane(repo, PaneKind.Panel, deps);
}

/** Close every panel and terminal, so the list does not leave them behind when it quits. */
export function closeExplorePanes(deps: TerminalDeps) {
  const panes = deps.mux.listPanes();

  for (const p of [...panelsIn(panes), ...terminalsIn(panes)]) deps.mux.closePane(p.id);
}

/** The repo whose apps to stop when `next` opens: the one open before it, unless that is `next` itself. */
export const appsToStop = (previous: string | undefined, next: string): string | undefined => (previous === next ? undefined : previous);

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

/** Rows above and below the repo list in `renderPicker`. */
export const PICKER_CHROME = 4;

/** Rows the repo list gets in a picker `height` rows tall. */
const pickerBody = (height: number) => Math.max(1, height - PICKER_CHROME);

/** The first repo shown, so the selected one stays inside a list `height` rows tall (chrome included). */
export function pickerOffset(selected: number, count: number, height: number): number {
  const body = pickerBody(height);

  return Math.max(0, Math.min(selected - Math.floor(body / 2), count - body));
}

export interface PickerView {
  repos: string[];
  selected: number;
  /** Repos with a checkout already, marked in the list. */
  checkedOut: ReadonlySet<string>;
  /** The repo whose panel is open beside the list. */
  open?: string;
  width: number;
  height: number;
  message?: string;
}

/** The repo list: the registered repos that fit, the selected one inverted, the open one marked `▸`. */
export function renderPicker(v: PickerView): string[] {
  const offset = pickerOffset(v.selected, v.repos.length, v.height);
  const shown = v.repos.slice(offset, offset + pickerBody(v.height));

  const list = shown.map((repo, i) => {
    const line = fit(`${repo === v.open ? "▸" : " "} ${v.checkedOut.has(repo) ? "●" : "○"} ${repo}`, v.width);

    return offset + i === v.selected ? inverse(line) : line;
  });

  const empty = v.repos.length ? [] : [fit("  no repos registered; add one with `overbridge repo add <name> <url>`", v.width)];

  return [fit(" Explore · default branches", v.width), "", ...empty, ...list, "", fit(v.message ?? dim(` ${legendOf(Keyset.explore, { [Action.Enter]: "open" })}`), v.width)];
}

/** The repo at 0-based screen `row`, if that row shows one. */
export function pickerHit(row: number, repos: readonly string[], selected: number, height: number): string | undefined {
  const i = row - 2;
  const body = pickerBody(height);

  return i >= 0 && i < body ? repos[pickerOffset(selected, repos.length, height) + i] : undefined;
}
