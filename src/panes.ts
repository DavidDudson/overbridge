import { getRepo } from "./config";
import { difftFacts } from "./difft-facts";
import { difftOptions, ignoreCommentsFor, type DifftOptions } from "./difft-options";
import { focusedDiff, focusedStats, type Noise } from "./focused-diff";
import * as git from "./git";
import { metaDir, root, selfCommand, worktreePath, wsDir } from "./paths";
import { orchestrationTab } from "./orchestration";
import { addNumstat, DEFAULT_VIEW, headerLine, parseNumstat, readDiffView, type DiffView, type Numstat } from "./diff-view";
import { type DiffConfig } from "./project-config";
import { loadRepoConfig } from "./config-read";
import { getWorkspace, readState } from "./state";
import { defaultMux, type Mux, type MuxPane } from "./mux";
import { findPane, paneTitle } from "./pane-title";
import type { PaneKind } from "./top";
import { MIN_CONTEXT, readCachedDiff, writeCachedDiff, focusedDiffArgs } from "./turn-diff-cache";
import { readTurnRing, readTurnSnapshot, worktreeTree } from "./turn-snapshot";
import { run, spawnCwd } from "./util";

/**
 * The claude / terminal / diff buttons. Claude is always open at the left of the tab; terminal and
 * diff open on demand in a column to its right, and a second press closes them. Panes are found by
 * the title the layout and this module give them, so nothing is stored.
 */

export { findPane, paneTitle };

/** Where a terminal opens: the first claimed repo's worktree, else the workspace dir. */
function terminalDir(ws: string): string {
  const repo = terminalRepo(ws);

  return repo ? worktreePath(ws, repo) : wsDir(ws);
}

const terminalRepo = (ws: string): string | undefined => Object.keys(getWorkspace(readState(), ws).repos)[0];

/** The terminal's command: the user's shell inside the repo's dev shell, or nothing (the multiplexer's default shell). */
function terminalCommand(ws: string, deps: PaneDeps): string[] {
  const repo = terminalRepo(ws);

  if (!repo) return [];

  try {
    if (!loadRepoConfig(worktreePath(ws, repo), repo).shell) return [];
  } catch {
    return [];
  }

  return [...deps.self, "shell", repo, "--ws", ws, "--", process.env.SHELL || "sh"];
}

export interface PaneDeps {
  mux: Mux;
  self: string[];
}

const defaultDeps = (): PaneDeps => ({ mux: defaultMux(), self: selfCommand() });

/**
 * Press of a pane button. Claude: focus it. Terminal / diff: close it if open, else open it to the
 * right of claude, or below the other right-hand pane when one is already there.
 */
export function togglePane(ws: string, kind: PaneKind, deps: PaneDeps = defaultDeps()): string | undefined {
  const { mux } = deps;
  const panes = mux.listPanes();
  const claude = findPane(panes, ws, "claude");

  if (kind === "claude") {
    if (!claude) return "no claude pane in this tab";
    mux.focusPane(claude.id);

    return undefined;
  }

  if (kind === "diff") return toggleDiffOverlay(ws, panes, claude, deps);

  const open = findPane(panes, ws, kind);

  if (open) {
    mux.closePane(open.id);

    if (claude) mux.focusPane(claude.id);

    return undefined;
  }

  const other = findPane(panes, ws, "diff");
  const anchor = other ?? claude;

  if (!anchor) return "no claude pane in this tab";

  const opened = mux.newPane({
    anchor: anchor.id,
    direction: other ? "down" : "right",
    title: paneTitle(ws, kind),
    cwd: terminalDir(ws),
    command: terminalCommand(ws, deps),
    closeOnExit: false,
  });

  return opened ? undefined : `could not open ${kind}`;
}

/** Title of the diff viewer overlay, which the diff button and the pager's `d` open. */
const overlayTitle = (ws: string) => `${paneTitle(ws, "diff")} (viewer)`;

/** The diff button: close the viewer overlay when it is open, else open it over the tab; the tab's own diff column is left alone. */
function toggleDiffOverlay(ws: string, panes: MuxPane[], claude: MuxPane | undefined, deps: PaneDeps): string | undefined {
  const open = panes.find((p) => !p.exited && p.tab === ws && p.title === overlayTitle(ws));

  if (open) {
    deps.mux.closePane(open.id);

    if (claude) deps.mux.focusPane(claude.id);

    return undefined;
  }

  return openDiffOverlay(ws, deps);
}

/**
 * Opens the diff overlay unless a live viewer already follows `diff-focus`; the branch scope reads in `less`, which cannot.
 */
export function showDiffViewer(ws: string, deps: PaneDeps = defaultDeps()): string | undefined {
  const isOpen = deps.mux.listPanes().some((p) => !p.exited && p.tab === ws && p.title === overlayTitle(ws));

  if (isOpen || (readDiffView(metaDir(), ws) ?? DEFAULT_VIEW).scope === "turn") return undefined;

  return openDiffOverlay(ws, deps);
}

/**
 * Shows the targeted diff panel (`diff-panel.ts`) where the diff is: a live viewer already polls for it; the column's branch scope
 * reads in `less`, which cannot, so the column is respawned into `diff-pane`, which runs the viewer while a panel is open and
 * hands the column back to `less` when it closes. A tab with no diff column gets the overlay.
 */
export function showDiffPanel(ws: string, deps: PaneDeps = defaultDeps()): string | undefined {
  const panes = deps.mux.listPanes();

  if (panes.some((p) => !p.exited && p.tab === ws && p.title === overlayTitle(ws))) return undefined;

  const column = findPane(panes, ws, "diff");

  if (!column) return openDiffOverlay(ws, deps);

  if ((readDiffView(metaDir(), ws) ?? DEFAULT_VIEW).scope === "turn") return undefined;

  return deps.mux.respawnPane(column.id, [...deps.self, "diff", "pane", "--ws", ws]) ? undefined : "could not open the panel in the diff column";
}

/**
 * Focus the Claude pane of `tab`'s tab; false when the tab has none (then focus stays where the multiplexer put it).
 * Takes a `Mux` so `overbridge go` can reach the session from outside it.
 */
/** Whether `ws` has a tab with its agent pane open; true outside a session, where panes cannot be read. */
export function hasAgentPane(ws: string, mux: Mux): boolean {
  return !mux.inSession() || (mux.tabs().includes(ws) && findPane(mux.listPanes(), ws, "claude") !== undefined);
}

export function focusClaude(tab: string, mux: Mux): boolean {
  const claude = findPane(mux.listPanes(), tab, "claude");

  return claude !== undefined && mux.focusPane(claude.id);
}

/** Delta needs room for side-by-side; below this many columns it is turned off. */
const SIDE_BY_SIDE_MIN_COLUMNS = 140;

/** The pager command for a diff: the user's `delta` (git config styles), whitespace hidden by the caller's `-w`. */
export function deltaCommand(columns: number, sideBySide = false): string[] {
  // delta has no --no-side-by-side, and the user's git config may turn side-by-side on, so the inline view removes the feature
  return ["delta", "--paging=never", `--width=${columns}`, sideBySide && columns >= SIDE_BY_SIDE_MIN_COLUMNS ? "--side-by-side" : "--features=-side-by-side"];
}

/** difftastic's side-by-side layout needs at least this many columns; narrower views get its inline display. */
export const DIFFT_SIDE_BY_SIDE_MIN_COLUMNS = 100;

/** The diff renderers `diff` can use, best first. */
export type DiffTool = "difft" | "delta" | "git";

/** The renderer to use given which programs are on PATH: difftastic, else delta, else git's own colours. */
export const pickDiffTool = (have: { difft: boolean; delta: boolean }): DiffTool => (have.difft ? "difft" : have.delta ? "delta" : "git");

/** What `difftCommand` narrows a diff to: the tree it compares against (the worktree when none) and the files it covers (all when none). */
export interface DiffScope {
  target?: string | undefined;
  paths?: string[] | undefined;
}

export interface DifftCommand {
  args: string[];
  env: Record<string, string>;
}

/** `git` arguments and extra environment that make git render `base` against the worktree with difftastic at `columns` wide. */
export function difftCommand(base: string, columns: number, sideBySide = false, scope: DiffScope = {}, options: DifftOptions = {}): DifftCommand {
  const { target, paths = [] } = scope;

  const command: DifftCommand = {
    args: ["-c", "diff.external=difft", "diff", "--ext-diff", base, ...(target ? [target] : []), ...(paths.length ? ["--", ...paths] : [])],
    env: { DFT_COLOR: "always", DFT_WIDTH: String(columns), DFT_DISPLAY: sideBySide && columns >= DIFFT_SIDE_BY_SIDE_MIN_COLUMNS ? "side-by-side-show-both" : "inline" },
  };

  if (options.context !== undefined) command.env.DFT_CONTEXT = String(options.context);

  if (options.ignoreComments) command.env.DFT_IGNORE_COMMENTS = "true";

  return command;
}

/** How `renderRepo` draws a diff: the width, the renderer, the layout, and optionally the files and difftastic options. */
export interface RenderSettings {
  columns: number;
  tool: DiffTool;
  sideBySide: boolean;
  paths?: string[] | undefined;
  options?: DifftOptions | undefined;
}

/** One repo's diff of `base` against `target` (the worktree when none), rendered; empty when nothing changed. */
export function renderRepo(at: RepoAt, settings: RenderSettings): string {
  const { dir, base, target } = at;
  const { columns, tool, sideBySide } = settings;
  const paths = settings.paths ?? [];

  if (tool === "difft") {
    const { args, env } = difftCommand(base, columns, sideBySide, { target, paths }, settings.options);
    const out = Bun.spawnSync({ cmd: ["git", "-C", dir, ...args], cwd: spawnCwd(), env: { ...process.env, ...env }, stdout: "pipe", stderr: "pipe" });

    if (out.exitCode === 0) return out.stdout.toString();

    // difft missing or crashed: an empty result would read as "no changes", so show the plain diff instead
    return renderRepo(at, { ...settings, tool: pickDiffTool({ difft: false, delta: !!Bun.which("delta") }) });
  }

  const raw = Bun.spawnSync({ cmd: ["git", "-C", dir, "diff", "-w", "--color=always", base, ...(target ? [target] : []), ...(paths.length ? ["--", ...paths] : [])], cwd: spawnCwd(), stdout: "pipe", stderr: "pipe" });

  if (!raw.stdout.length || tool === "git") return raw.stdout.toString();

  const piped = Bun.spawnSync({ cmd: deltaCommand(columns, sideBySide), cwd: dir, stdin: raw.stdout, stdout: "pipe", stderr: "pipe" });

  // delta rejecting a flag (its options differ between versions) must not read as no changes
  return piped.exitCode === 0 ? piped.stdout.toString() : raw.stdout.toString();
}

/** The unified diff the focused views are built from: git asked for enough context to show the larger of the two settings. */
export function rawFocusedDiff(dir: string, base: string, settings: DiffConfig, target?: string) {
  const context = Math.max(MIN_CONTEXT, settings.context, settings.relaxedContext);
  // two trees never change, so their diff is read from the cache the hook filled when the turn stopped
  const cached = target ? readCachedDiff(metaDir(), base, target, context) : undefined;

  if (cached !== undefined) return { exitCode: 0, stdout: Buffer.from(cached), stderr: Buffer.alloc(0) };

  const out = Bun.spawnSync({ cmd: ["git", "-C", dir, ...focusedDiffArgs(context, base, target)], cwd: spawnCwd(), stdout: "pipe", stderr: "pipe" });

  if (target && out.exitCode === 0) writeCachedDiff(metaDir(), base, target, context, out.stdout.toString());

  return out;
}

/** One repo's focused diff (noise collapsed); the plain renderer's output if git fails, so a failure never reads as no changes. */
function renderRepoFocused(at: RepoAt, columns: number, tool: DiffTool, focus: FocusMode): string {
  const { dir, base, target } = at;
  const settings = diffSettings(dir);
  const raw = rawFocusedDiff(dir, base, settings, target);

  if (raw.exitCode !== 0) return renderRepo(at, { columns, tool, sideBySide: false });

  const options = { keep: focus.keep, facts: difftFacts(dir, base, undefined, undefined, target), generated: settings.generated, context: contextLines(settings, focus.relaxed), hideImports: focus.hideImports };
  const text = raw.stdout.toString();

  return focus.stats ? focusedStats(text, options) : focusedDiff(text, options);
}

/** The repo's diff settings; the defaults when its config does not load, so a bad config never hides a diff. */
export function diffSettings(dir: string): DiffConfig {
  try {
    return loadRepoConfig(dir).diff;
  } catch {
    return { generated: [], context: 1, relaxedContext: 3 };
  }
}

/** Lines of context the focused diff keeps around a change. */
export const contextLines = (settings: DiffConfig, relaxed = false) => (relaxed ? settings.relaxedContext : settings.context);

/** How long a following diff waits before it looks for changes again. */
export const FOLLOW_POLL_MS = 5_000;

/** A viewer that exits sooner than this was not shown (no terminal): wait before looking again instead of spinning. */
export const PAGER_MIN_MS = 200;

/** Open the diff viewer (`overbridge diff viewer`: a file list beside the scrolling side-by-side diff) as an overlay on the current tab. */
export function openDiffOverlay(ws: string, deps: PaneDeps = defaultDeps()): string | undefined {
  const opened = deps.mux.newPane({
    anchor: deps.mux.ownPaneId() ?? findPane(deps.mux.listPanes(), ws, "claude")?.id ?? "",
    direction: "right",
    title: overlayTitle(ws),
    cwd: terminalDir(ws),
    command: [...deps.self, "diff", "viewer", "--ws", ws],
    closeOnExit: true,
    floating: true,
  });

  return opened ? undefined : "could not open the diff viewer";
}

/** Opens the artifacts viewer over the tab: `ws`'s artifacts, or every workspace's when `ws` is an orchestration tab (it has none of its own). */
export function openArtifactsOverlay(ws: string, deps: PaneDeps = defaultDeps()): string | undefined {
  const orchestration = orchestrationTab(ws) !== undefined;

  const opened = deps.mux.newPane({
    anchor: deps.mux.ownPaneId() ?? findPane(deps.mux.listPanes(), ws, "claude")?.id ?? "",
    direction: "right",
    title: `${ws} · artifacts`,
    cwd: orchestration ? root() : terminalDir(ws),
    command: [...deps.self, "artifacts", "viewer", ...(orchestration ? ["--all"] : ["--ws", ws])],
    closeOnExit: true,
    floating: true,
  });

  return opened ? undefined : "could not open the artifacts viewer";
}

/** What the diff command shows: the starting view, and the focused mode's settings. */
export interface DiffOptions {
  view: DiffView;
  /** Noise kinds the focused mode shows anyway. */
  keep: ReadonlySet<Noise>;
  /** Print the focused counts instead of the diff. */
  stats?: boolean;
  /** Hide every import change without a trace. */
  hideImports?: boolean;
}

/** What an empty diff says, by view: a turn view with no recorded turn is told apart from a turn that changed nothing. */
export function emptyMessage(ws: string, view: DiffView): string {
  if (view.scope === "branch") return "no changes";

  if (view.at !== undefined) return readTurnRing(metaDir(), ws).some((t) => t.at === view.at) ? "no changes in this turn" : "this turn is no longer kept";

  return readTurnSnapshot(metaDir(), ws) ? "no changes in the last turn" : "no turn recorded yet: send a prompt first";
}

/**
 * `overbridge diff`: each claimed repo's changes since it left the default branch (committed and uncommitted), or with the turn
 * scope only what the agent's last turn changed, printed once. The focused mode (the default) prints the diff without its noise (see
 * `src/focused-diff.ts`); the full mode renders it inline with difftastic (else delta, else plain git). The tab's own diff column is
 * `overbridge diff viewer`, which follows the changes; `sideBySide` renders the one-shot overlay text.
 */
export function diff(ws: string, sideBySide = false, options: DiffOptions = { view: DEFAULT_VIEW, keep: new Set() }) {
  const view = options.view;
  const focus: FocusMode | undefined = view.mode === "focused" ? { keep: options.keep, stats: options.stats, relaxed: view.relaxed, hideImports: options.hideImports } : undefined;
  const out = renderDiff(ws, process.stdout.columns ?? 80, { sideBySide, focus, view });

  console.log(out || emptyMessage(ws, view));
}

/** Focused mode: show the diff without its noise; `keep` lists the noise kinds to show anyway. */
interface FocusMode {
  keep: ReadonlySet<Noise>;
  /** Print the counts (files and lines before and after, what hid the rest) instead of the diff. */
  stats?: boolean;
  /** Keep the repo's `diff.relaxed-context` lines around a change instead of `diff.context`. */
  relaxed?: boolean;
  /** Hide every import change without a trace (no marker, no count). */
  hideImports?: boolean;
}

/** The files and lines `base` to `target` (the worktree when none) changed in `dir`; `ignoreSpace` for the full mode, which hides whitespace. */
function readNumstat(dir: string, base: string, ignoreSpace: boolean, target?: string): Numstat {
  const out = Bun.spawnSync({ cmd: ["git", "-C", dir, "diff", "--numstat", "-M", ...(ignoreSpace ? ["-w"] : []), base, ...(target ? [target] : []), "--"], cwd: spawnCwd(), stdout: "pipe", stderr: "pipe" });

  return parseNumstat(out.stdout.toString());
}

/** One repo's two sides of a diff: `base` against `target`, or against the worktree when there is no target. */
export interface DiffTarget {
  repo: string;
  dir: string;
  base: string;
  target?: string;
}

type RepoAt = Pick<DiffTarget, "dir" | "base" | "target">;

/**
 * What each claimed repo's diff compares: the merge base with the default branch and the worktree, or in the turn
 * scope the tree recorded when the last prompt began and the tree now. A repo with no recorded turn start is left out.
 */
export function diffTargets(ws: string, view?: DiffView): DiffTarget[] {
  const turn = view?.scope === "turn" ? turnBases(ws, view) : undefined;

  return Object.keys(getWorkspace(readState(), ws).repos).flatMap((repo) => {
    const dir = worktreePath(ws, repo);
    const found = turn ? turnTarget(repo, dir, turn) : branchTarget(repo, dir);

    return found ? [found] : [];
  });
}

/** The tree the last prompt began at, or the pinned turn's trees when the view names one. */
interface TurnBases {
  snapshot: ReturnType<typeof readTurnSnapshot>;
  pinned: ReturnType<typeof readTurnRing>[number] | undefined;
}

function turnBases(ws: string, view: DiffView): TurnBases {
  const at = view.at;

  return { snapshot: at === undefined ? readTurnSnapshot(metaDir(), ws) : undefined, pinned: at === undefined ? undefined : readTurnRing(metaDir(), ws).find((t) => t.at === at) };
}

function turnTarget(repo: string, dir: string, { snapshot, pinned }: TurnBases): DiffTarget | undefined {
  const base = pinned ? pinned.start[repo] : snapshot?.trees[repo];
  // a closed turn ends at its recorded tree (so cached diffs apply); a running one at the worktree now
  const target = !base ? undefined : pinned?.end ? pinned.end[repo] : worktreeTree(dir);

  return base && target ? { repo, dir, base, target } : undefined;
}

function branchTarget(repo: string, dir: string): DiffTarget {
  const def = (() => {
    try {
      return git.defaultBranch(getRepo(repo));
    } catch {
      return undefined;
    }
  })();

  return { repo, dir, base: (def && run(["git", "-C", dir, "merge-base", "HEAD", `origin/${def}`]).stdout) || "HEAD" };
}

/**
 * Every claimed repo's changes since it left the default branch (committed and uncommitted), rendered; empty when none.
 * With a `view` each repo starts with its header (what is shown, files changed, lines added and deleted), and the turn
 * scope diffs the tree recorded when the last prompt began against the worktree now.
 */
export function renderDiff(ws: string, columns: number, options: DiffRender = {}): string {
  const { focus, view } = options;

  const context: SectionContext = {
    columns,
    tool: options.tool ?? pickDiffTool({ difft: !!Bun.which("difft"), delta: !!Bun.which("delta") }),
    sideBySide: options.sideBySide ?? false,
    ignoreComments: focus ? false : ignoreCommentsFor(ws),
    focus,
    view,
  };

  const sections = diffTargets(ws, view).flatMap((target) => renderSection(target, context) ?? []);
  const total = sections.reduce((n, s) => addNumstat(n, s.stat), { files: 0, added: 0, deleted: 0 });
  const many = Object.keys(getWorkspace(readState(), ws).repos).length > 1;

  return sections.map((s) => `${sectionHead(s, { view, focus, many, total })}${s.text}\n`).join("");
}

/** What `renderDiff` shows: the renderer (the best on PATH when none), the layout, the focused mode, and the view. */
interface DiffRender {
  tool?: DiffTool | undefined;
  sideBySide?: boolean | undefined;
  focus?: FocusMode | undefined;
  view?: DiffView | undefined;
}

interface SectionContext {
  columns: number;
  tool: DiffTool;
  sideBySide: boolean;
  ignoreComments: boolean;
  focus: FocusMode | undefined;
  view: DiffView | undefined;
}

interface Section {
  repo: string;
  text: string;
  stat: Numstat;
}

/** One repo's rendered diff with its line counts; undefined when nothing changed. */
function renderSection(target: DiffTarget, c: SectionContext): Section | undefined {
  const text = c.focus
    ? renderRepoFocused(target, c.columns, c.tool, c.focus)
    : renderRepo(target, { columns: c.columns, tool: c.tool, sideBySide: c.sideBySide, options: difftOptions(diffSettings(target.dir), c.view?.relaxed ?? false, c.ignoreComments) });

  if (!text.trim()) return undefined;

  const counted = c.view && !c.focus?.stats;

  return { repo: target.repo, text, stat: counted ? readNumstat(target.dir, target.base, !c.focus, target.target) : { files: 0, added: 0, deleted: 0 } };
}

/** What each section's header needs beyond the section itself. */
interface HeadContext {
  view: DiffView | undefined;
  focus: FocusMode | undefined;
  many: boolean;
  total: Numstat;
}

function sectionHead(s: Section, h: HeadContext): string {
  if (h.view && !h.focus?.stats) return `${headerLine(h.view, h.many ? s.stat : h.total, h.many ? s.repo : undefined)}\n`;

  return h.many ? `\x1b[1m\u{2500}\u{2500} ${s.repo} \u{2500}\u{2500}\x1b[0m\n` : "";
}
