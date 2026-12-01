import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { getRepo } from "./config";
import { difftFacts } from "./difft-facts";
import { focusedDiff, focusedStats, type Noise } from "./focused-diff";
import * as git from "./git";
import { metaDir, root, selfCommand, worktreePath, wsDir } from "./paths";
import { orchestrationTab } from "./orchestration";
import { addNumstat, DEFAULT_VIEW, headerLine, parseNumstat, readDiffView, toggled, writeDiffView, type DiffView, type Numstat } from "./diff-view";
import { loadRepoConfig, type DiffConfig } from "./project-config";
import { getWorkspace, readState } from "./state";
import { defaultMux, type Mux, type MuxPane } from "./mux";
import { findPane, paneTitle } from "./pane-title";
import type { PaneKind } from "./top";
import { readTurnSnapshot, worktreeTree } from "./turn-snapshot";
import { run, shellQuote, spawnCwd } from "./util";

/**
 * The claude / terminal / diff buttons. Claude is always open at the left of the tab; terminal and
 * diff open on demand in a column to its right, and a second press closes them. Panes are found by
 * the title the layout and this module give them, so nothing is stored.
 */

export { findPane, paneTitle };

/** Where a terminal opens: the first claimed repo's worktree, else the workspace dir. */
export function terminalDir(ws: string): string {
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
export const overlayTitle = (ws: string) => `${paneTitle(ws, "diff")} (viewer)`;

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
 * Focus the Claude pane of `tab`'s tab; false when the tab has none (then focus stays where the multiplexer put it).
 * Takes a `Mux` so `overbridge go` can reach the session from outside it.
 */
export function focusClaude(tab: string, mux: Mux): boolean {
  const claude = findPane(mux.listPanes(), tab, "claude");

  return claude !== undefined && mux.focusPane(claude.id);
}

/** Delta needs room for side-by-side; below this many columns it is turned off. */
export const SIDE_BY_SIDE_MIN_COLUMNS = 140;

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

export interface DifftCommand {
  args: string[];
  env: Record<string, string>;
}

/** `git` arguments and extra environment that make git render `base` against the worktree with difftastic at `columns` wide. */
export function difftCommand(base: string, columns: number, sideBySide = false, target?: string, paths: string[] = []): DifftCommand {
  return {
    args: ["-c", "diff.external=difft", "diff", "--ext-diff", base, ...(target ? [target] : []), ...(paths.length ? ["--", ...paths] : [])],
    env: { DFT_COLOR: "always", DFT_WIDTH: String(columns), DFT_DISPLAY: sideBySide && columns >= DIFFT_SIDE_BY_SIDE_MIN_COLUMNS ? "side-by-side-show-both" : "inline" },
  };
}

/** One repo's diff of `base` against `target` (the worktree when none), rendered; empty when nothing changed. */
export function renderRepo(dir: string, base: string, columns: number, tool: DiffTool, sideBySide: boolean, target?: string, paths: string[] = []): string {
  if (tool === "difft") {
    const { args, env } = difftCommand(base, columns, sideBySide, target, paths);
    const out = Bun.spawnSync({ cmd: ["git", "-C", dir, ...args], cwd: spawnCwd(), env: { ...process.env, ...env }, stdout: "pipe", stderr: "pipe" });

    if (out.exitCode === 0) return out.stdout.toString();

    // difft missing or crashed: an empty result would read as "no changes", so show the plain diff instead
    return renderRepo(dir, base, columns, pickDiffTool({ difft: false, delta: !!Bun.which("delta") }), sideBySide, target, paths);
  }

  const raw = Bun.spawnSync({ cmd: ["git", "-C", dir, "diff", "-w", "--color=always", base, ...(target ? [target] : []), ...(paths.length ? ["--", ...paths] : [])], cwd: spawnCwd(), stdout: "pipe", stderr: "pipe" });

  if (!raw.stdout.length || tool === "git") return raw.stdout.toString();

  const piped = Bun.spawnSync({ cmd: deltaCommand(columns, sideBySide), cwd: dir, stdin: raw.stdout, stdout: "pipe", stderr: "pipe" });

  // delta rejecting a flag (its options differ between versions) must not read as no changes
  return piped.exitCode === 0 ? piped.stdout.toString() : raw.stdout.toString();
}

/** The unified diff the focused views are built from: git asked for enough context to show the larger of the two settings. */
export function rawFocusedDiff(dir: string, base: string, settings: DiffConfig, target?: string) {
  const context = Math.max(3, settings.context, settings.relaxedContext);

  return Bun.spawnSync({
    cmd: ["git", "-C", dir, "-c", "core.quotepath=off", "diff", "--no-ext-diff", "--no-textconv", "--no-color", "--src-prefix=a/", "--dst-prefix=b/", "--submodule=short", "--ignore-submodules=none", "-M", `-U${context}`, base, ...(target ? [target] : []), "--"],
    cwd: spawnCwd(),
    stdout: "pipe",
    stderr: "pipe",
  });
}

/** One repo's focused diff (noise collapsed); the plain renderer's output if git fails, so a failure never reads as no changes. */
function renderRepoFocused(dir: string, base: string, columns: number, tool: DiffTool, focus: FocusMode, target?: string): string {
  const settings = diffSettings(dir);
  const raw = rawFocusedDiff(dir, base, settings, target);

  if (raw.exitCode !== 0) return renderRepo(dir, base, columns, tool, false, target);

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

/** A pager that exits sooner than this was not shown (no `less` on PATH): wait before looking again instead of spinning. */
const PAGER_MIN_MS = 200;

/** The shell less runs its `!` commands in, whatever the user's login shell is. */
const POSIX_SHELL = "/bin/sh";

/** Environment variable carrying the shell command `d` runs in the inline pager. */
const OVERLAY_ENV = "OVERBRIDGE_DIFF_OVERLAY";

/** Environment variables carrying the commands `t` (turn/branch) and `m` (focused/full) run in the following pager. */
const TOGGLE_ENV = { scope: "OVERBRIDGE_DIFF_SCOPE", mode: "OVERBRIDGE_DIFF_MODE", context: "OVERBRIDGE_DIFF_CONTEXT" } as const;

/** `--lesskey-src` arrived in less 582; an older less rejects it and exits without paging. */
const LESSKEY_SRC_MIN_VERSION = 582;

/** Whether the installed `less` takes `--lesskey-src`; without it the pager runs plain and `d` does nothing. */
function lessTakesLesskey(): boolean {
  try {
    const version = /^less (\d+)/.exec(Bun.spawnSync({ cmd: ["less", "--version"], stdout: "pipe", stderr: "pipe" }).stdout.toString());

    return version !== null && Number(version[1]) >= LESSKEY_SRC_MIN_VERSION;
  } catch {
    return false;
  }
}

/**
 * The less key file for the diff pager: in the inline pane `d` runs the shell command in `OVERLAY_ENV` (`!` runs it
 * from inside less, and the second newline answers its "press RETURN"); in the overlay itself `d` quits, so the same
 * key toggles it away. With `toggles`, `t`, `m` and `c` (relaxed context) run the commands in `TOGGLE_ENV` the same way and then quit, so the
 * following loop renders again with the flipped view.
 */
export const diffLesskey = (opensOverlay: boolean, toggles = false) =>
  `#command\n${opensOverlay ? `d noaction !eval "$${OVERLAY_ENV}"\\n\\n` : "d quit"}\n${toggles ? `t noaction !eval "$${TOGGLE_ENV.scope}"\\n\\nq\nm noaction !eval "$${TOGGLE_ENV.mode}"\\n\\nq\nc noaction !eval "$${TOGGLE_ENV.context}"\\n\\nq\n` : ""}`;

/** What the pager's keys run: the overlay command, and the toggle commands of a following diff. */
export interface PagerKeys {
  overlay?: string;
  toggles?: { scope: string; mode: string; context: string };
}

/** The pager's environment: the commands travel in it so less cannot rewrite them, and `SHELL` is pinned to sh because they need POSIX `eval`. */
export function pagerEnv(keys: PagerKeys, base: NodeJS.ProcessEnv) {
  const env: NodeJS.ProcessEnv = { ...base, SHELL: POSIX_SHELL };

  if (keys.overlay !== undefined) env[OVERLAY_ENV] = keys.overlay;

  if (keys.toggles) {
    env[TOGGLE_ENV.scope] = keys.toggles.scope;
    env[TOGGLE_ENV.mode] = keys.toggles.mode;
    env[TOGGLE_ENV.context] = keys.toggles.context;
  }

  return env;
}

/** Page `out`, with the `d`, `t` and `m` keys when `keys` has them and less supports it. */
function diffPager(out: string, keys: PagerKeys) {
  if (!lessTakesLesskey()) {
    Bun.spawnSync({ cmd: ["less", "-R"], cwd: spawnCwd(), stdin: Buffer.from(out), stdout: "inherit", stderr: "inherit" });

    return;
  }

  const dir = mkdtempSync(join(tmpdir(), "overbridge-less-"));
  const keyFile = join(dir, "keys");

  const env = pagerEnv(keys, process.env);

  try {
    writeFileSync(keyFile, diffLesskey(keys.overlay !== undefined, keys.toggles !== undefined));
    Bun.spawnSync({
      cmd: ["less", "-R", `--lesskey-src=${keyFile}`],
      cwd: spawnCwd(),
      env,
      stdin: Buffer.from(out),
      stdout: "inherit",
      stderr: "inherit",
    });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** Open the diff viewer (`overbridge diff-viewer`: a file list beside the scrolling side-by-side diff) as an overlay on the current tab. */
export function openDiffOverlay(ws: string, deps: PaneDeps = defaultDeps()): string | undefined {
  const opened = deps.mux.newPane({
    anchor: deps.mux.ownPaneId() ?? findPane(deps.mux.listPanes(), ws, "claude")?.id ?? "",
    direction: "right",
    title: overlayTitle(ws),
    cwd: terminalDir(ws),
    command: [...deps.self, "diff-viewer", "--ws", ws],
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

/** Wait up to `ms` for one key; undefined on timeout or when stdin is not a terminal. Ctrl-C exits. */
function waitKey(ms: number): Promise<string | undefined> {
  return new Promise((resolve) => {
    const { stdin } = process;

    if (!stdin.isTTY) {
      setTimeout(() => resolve(undefined), ms);

      return;
    }

    const done = (key?: string) => {
      clearTimeout(timer);
      stdin.off("data", onData);
      stdin.setRawMode(false);
      stdin.pause();
      resolve(key);
    };

    const onData = (chunk: Buffer) => {
      const key = chunk.toString();

      if (key === "\x03") process.exit(130);
      done(key);
    };

    const timer = setTimeout(() => done(), ms);

    stdin.setRawMode(true);
    stdin.resume();
    stdin.on("data", onData);
  });
}

/** What an empty diff says, by view: a turn view with no recorded turn is told apart from a turn that changed nothing. */
export function emptyMessage(ws: string, view: DiffView): string {
  if (view.scope === "branch") return "no changes";

  return readTurnSnapshot(metaDir(), ws) ? "no changes in the last turn" : "no turn recorded yet: send a prompt first";
}

/**
 * `overbridge diff [--follow]`: each claimed repo's changes since it left the default branch (committed
 * and uncommitted), or with the turn scope only what the agent's last turn changed. The focused mode (the default)
 * prints the diff without its noise (see `src/focused-diff.ts`); the full mode renders it inline with difftastic
 * (else delta, else plain git) and pages it. With `follow` it never exits: it waits for changes, `q` in the pager
 * refreshes, and `t` / `m` flip the scope and the mode. `sideBySide` renders the one-shot overlay that `d` opens.
 */
export async function diff(ws: string, follow = false, sideBySide = false, options: DiffOptions = { view: DEFAULT_VIEW, keep: new Set() }) {
  const self = selfCommand();
  const meta = metaDir();
  const command = (...args: string[]) => [...self, "diff", "--ws", ws, ...args].map(shellQuote).join(" ");
  let view = options.view;

  if (follow) writeDiffView(meta, ws, view);

  for (;;) {
    if (follow) view = readDiffView(meta, ws) ?? view;

    const focus: FocusMode | undefined = view.mode === "focused" ? { keep: options.keep, stats: options.stats, relaxed: view.relaxed, hideImports: options.hideImports } : undefined;
    const out = renderDiff(ws, process.stdout.columns ?? 80, undefined, sideBySide, focus, view);

    if (out) {
      const startedMs = Date.now();

      diffPager(out, {
        overlay: sideBySide || focus ? undefined : command("--overlay"),
        toggles: follow ? { scope: command("--toggle", "scope"), mode: command("--toggle", "mode"), context: command("--toggle", "context") } : undefined,
      });

      if (follow && Date.now() - startedMs < PAGER_MIN_MS) Bun.sleepSync(FOLLOW_POLL_MS);
    } else {
      if (follow) process.stdout.write("\x1b[2J\x1b[H");
      console.log(`${emptyMessage(ws, view)}${follow ? ` \u00b7 ${view.scope} \u00b7 ${view.mode} (t: turn/branch, m: focused/full, c: relaxed)` : ""}`);

      if (!follow) {
        Bun.sleepSync(2_000);

        return;
      }

      const key = await waitKey(FOLLOW_POLL_MS);

      const what = key === "t" ? "scope" : key === "m" ? "mode" : key === "c" ? "context" : undefined;

      if (what) writeDiffView(meta, ws, toggled(view, what));
    }

    if (!follow || sideBySide) return;
  }
}

/** Focused mode: show the diff without its noise; `keep` lists the noise kinds to show anyway. */
export interface FocusMode {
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

/**
 * What each claimed repo's diff compares: the merge base with the default branch and the worktree, or in the turn
 * scope the tree recorded when the last prompt began and the tree now. A repo with no recorded turn start is left out.
 */
export function diffTargets(ws: string, view?: DiffView): DiffTarget[] {
  const snapshot = view?.scope === "turn" ? readTurnSnapshot(metaDir(), ws) : undefined;
  const out: DiffTarget[] = [];

  for (const repo of Object.keys(getWorkspace(readState(), ws).repos)) {
    const dir = worktreePath(ws, repo);

    if (view?.scope === "turn") {
      const base = snapshot?.trees[repo];
      const target = base ? worktreeTree(dir) : undefined;

      if (base && target) out.push({ repo, dir, base, target });

      continue;
    }

    const def = (() => {
      try {
        return git.defaultBranch(getRepo(repo));
      } catch {
        return undefined;
      }
    })();

    out.push({ repo, dir, base: (def && run(["git", "-C", dir, "merge-base", "HEAD", `origin/${def}`]).stdout) || "HEAD" });
  }

  return out;
}

/**
 * Every claimed repo's changes since it left the default branch (committed and uncommitted), rendered; empty when none.
 * With a `view` each repo starts with its header (what is shown, files changed, lines added and deleted), and the turn
 * scope diffs the tree recorded when the last prompt began against the worktree now.
 */
export function renderDiff(
  ws: string,
  columns: number,
  tool: DiffTool = pickDiffTool({ difft: !!Bun.which("difft"), delta: !!Bun.which("delta") }),
  sideBySide = false,
  focus?: FocusMode,
  view?: DiffView,
): string {
  const repos = Object.keys(getWorkspace(readState(), ws).repos);
  let out = "";
  const sections: { repo: string; text: string; stat: Numstat }[] = [];

  for (const { repo, dir, base, target } of diffTargets(ws, view)) {
    const text = focus ? renderRepoFocused(dir, base, columns, tool, focus, target) : renderRepo(dir, base, columns, tool, sideBySide, target);

    if (!text.trim()) continue;

    sections.push({ repo, text, stat: view && !focus?.stats ? readNumstat(dir, base, !focus, target) : { files: 0, added: 0, deleted: 0 } });
  }

  const total = sections.reduce((n, s) => addNumstat(n, s.stat), { files: 0, added: 0, deleted: 0 });

  for (const { repo, text, stat } of sections) {
    const head = view && !focus?.stats ? `${headerLine(view, repos.length > 1 ? stat : total, repos.length > 1 ? repo : undefined)}\n` : repos.length > 1 ? `\x1b[1m\u2500\u2500 ${repo} \u2500\u2500\x1b[0m\n` : "";

    out += `${head}${text}\n`;
  }

  return out;
}
