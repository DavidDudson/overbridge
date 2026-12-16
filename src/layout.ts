import { existsSync, readdirSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { leaderKey, SIDEBAR_WIDTH, sidebarWidth } from "./config";
import { ORCHESTRATION_TABS, type OrchestrationTab } from "./orchestration";
import { expandRootDir, sessionName, worktreePath, wsDir } from "./paths";
import { turnsTitle } from "./pane-title";
import { TOP_ROWS, TURNS_ROWS } from "./pane-widths";
import { loadRootLayers } from "./project-config";
import { agentOf, readState } from "./state";
import { AgentKind } from "./agent-kind";
import { DEFAULT_LEADER } from "./leader";
import { layoutScript, tmuxConf } from "./tmux-layout";
import { errorMessage } from "./util";

export { SIDEBAR_WIDTH };

export interface LayoutOptions {
  /** Workspaces whose agent should resume its last conversation (`claude --continue`). */
  resume?: ReadonlySet<string>;
  sidebarWidth?: number;
  /** Where each workspace's agent starts (`agentDirs`); a workspace missing here uses its root. */
  agentDirs?: Readonly<Record<string, string>>;
}

export interface TabOptions {
  /** Resume the agent's last conversation (`claude --continue`). */
  resume?: boolean;
  sidebarWidth?: number;
  /** First message for the agent, e.g. `/loop-item 51`. Sent after the resumed conversation when `resume` is set. */
  prompt?: string;
  focus?: boolean;
  /** Folder the agent pane opens in (`agentDir`); the workspace root when unset. */
  agentCwd?: string;
}

/** One pane of a tab: a command in a folder, with the title other code finds it by. */
export interface PaneSpec {
  name: string;
  cwd: string;
  /** The program and its arguments. */
  command: string[];
  /** Columns (the sidebar) or rows (the top and turns panels); the pane shares the rest equally when unset. */
  size?: number;
  /** Show the pane's title in a rounded border above it, as the Workspaces pane has. */
  frame?: boolean;
  /** The pane's share of the pane it is split from, in percent; `size` is used when unset. */
  percent?: number;
}

/**
 * A tab as data, so `tmux-layout.ts` renders it: the sidebar down the left, and beside it
 * the optional top panel over the main pane (the agent, or an orchestration tab's own pane).
 */
export interface TabSpec {
  name: string;
  focus: boolean;
  sidebar: PaneSpec;
  top?: PaneSpec;
  main: PaneSpec;
  /** A pane open to the main pane's right from the start: a workspace tab's diff. */
  side?: PaneSpec;
  /** A pane above the main pane from the start: a workspace tab's turns panel. */
  turns?: PaneSpec;
}

/**
 * One workspace's tab: the sidebar down the left; the rest holds the top panel across the
 * top, then the agent with the diff open to its right. The diff and terminal buttons toggle those panes.
 */
export function workspaceTabSpec(ws: string, self: string[], opts: TabOptions = {}): TabSpec {
  const width = opts.sidebarWidth ?? SIDEBAR_WIDTH;
  const agentArgs = [...(opts.resume ? ["--continue"] : []), ...(opts.prompt ? ["--", opts.prompt] : [])];
  // `overbridge claude` drops one leading `--` as its own separator, so the prompt keeps the `--` that marks it
  const extra = agentArgs.length ? ["--", ...agentArgs] : [];

  return {
    name: ws,
    focus: opts.focus ?? false,
    sidebar: { name: "sidebar", cwd: wsDir(ws), command: [...self, "sidebar", "--ws", ws], size: width },
    top: { name: "top", cwd: wsDir(ws), command: [...self, "top", "--ws", ws], size: TOP_ROWS },
    main: { name: `${ws} · claude`, cwd: opts.agentCwd ?? wsDir(ws), command: [...self, "claude", ws, ...extra], frame: true },
    side: diffSideSpec(ws, self),
    turns: turnsSpec(ws, self),
  };
}

/** A workspace tab's turns panel, above Claude; the title is `turnsTitle`'s. It opens small and asks for the rows its list needs (`planHeights`); Claude keeps the rest. */
export const turnsSpec = (ws: string, self: string[]): PaneSpec => ({
  name: turnsTitle(ws),
  cwd: wsDir(ws),
  command: [...self, "turns", "--ws", ws],
  size: TURNS_ROWS,
  frame: true,
});

/** A workspace tab's diff column; the title is the one `paneTitle(ws, "diff")` gives, so the diff button finds it. */
export const diffSideSpec = (ws: string, self: string[]): PaneSpec => ({
  name: `${ws} · diff`,
  cwd: wsDir(ws),
  command: [...self, "diff-pane", "--ws", ws],
  frame: true,
});

/** An orchestration tab: the sidebar down the left, Claude in the tab's folder filling the rest. No top panel. */
export function orchestrationTabSpec(t: OrchestrationTab, self: string[], opts: Omit<TabOptions, "prompt"> = {}): TabSpec {
  const width = opts.sidebarWidth ?? SIDEBAR_WIDTH;
  const dir = t.dir();

  const main: PaneSpec = {
    name: t.pane ? `${t.tab} · ${t.pane}` : `${t.tab} · claude`,
    cwd: dir,
    command: [...self, ...(t.pane ? [t.pane] : ["claude", t.tab, ...(opts.resume ? ["--continue"] : [])])],
  };

  // the agent is a full-screen program we cannot draw in; the tab's own panes (`@prs`, `@perf`...) frame themselves
  if (!t.pane) {
    main.frame = true;
  }

  return {
    name: t.tab,
    focus: opts.focus ?? false,
    sidebar: { name: "sidebar", cwd: dir, command: [...self, "sidebar", "--ws", t.tab], size: width },
    main,
  };
}


/** The tabs of a fresh session in order: the orchestration tabs, then one per workspace. The first has focus. */
export function layoutSpecs(workspaces: string[], self: string[], opts: LayoutOptions = {}): TabSpec[] {
  const width = opts.sidebarWidth === undefined ? {} : { sidebarWidth: opts.sidebarWidth };

  const orchestration = ORCHESTRATION_TABS.map((t, i) =>
    orchestrationTabSpec(t, self, { resume: opts.resume?.has(t.tab) ?? false, ...width, focus: i === 0 }),
  );

  return [
    ...orchestration,
    ...workspaces.map((ws, i) => {
      const tabOpts: TabOptions = { resume: opts.resume?.has(ws) ?? false, ...width, focus: orchestration.length + i === 0 };
      const agentCwd = opts.agentDirs?.[ws];

      if (agentCwd) tabOpts.agentCwd = agentCwd;

      return workspaceTabSpec(ws, self, tabOpts);
    }),
  ];
}

/** The configured leader; a bad `[keys] leader` warns and falls back to the default, so it never stops the session from starting. */
function leaderOrDefault() {
  try {
    return leaderKey();
  } catch (e) {
    process.stderr.write(`overbridge: ${errorMessage(e)}; using the default leader\n`);

    return DEFAULT_LEADER;
  }
}

/**
 * The directory Claude keeps transcripts in for sessions started in `dir`: under `$CLAUDE_CONFIG_DIR` when it is
 * set (Claude reads it too), else `<home>/.claude`. A `home` passed in always wins, so tests stay in their own folder.
 */
export const transcriptDir = (dir: string, home?: string) => join(home === undefined ? process.env.CLAUDE_CONFIG_DIR || join(homedir(), ".claude") : join(home, ".claude"), "projects", dir.replace(/[^A-Za-z0-9]/g, "-"));

export const hasTranscript = (dir: string, home?: string) => {
  const transcripts = transcriptDir(dir, home);

  return existsSync(transcripts) && readdirSync(transcripts).some((f) => f.endsWith(".jsonl"));
};

/**
 * The folder `ws`'s agent starts in, so Claude finds the repo's `overbridge.yml` from its cwd. One repo: that
 * repo's worktree. Several: the first claimed, which is the repo `overbridge start` was given. None: the workspace
 * root. A workspace whose only transcripts are in its root keeps starting there, so `--continue` still resumes it.
 */
export function agentDir(ws: string, repos: readonly string[], home?: string, agent: AgentKind = AgentKind.Claude): string {
  const [first] = repos;

  // agy reads AGENTS.md and .agents/ only from its start folder up to the repo root, so it starts above the repos
  if (agent === AgentKind.Agy) return wsDir(ws);

  if (!first) return wsDir(ws);
  const repo = worktreePath(ws, first);

  return !hasTranscript(repo, home) && hasTranscript(wsDir(ws), home) ? wsDir(ws) : repo;
}

/** `agentDir` for a workspace in the state file; the root for one that is not in it. */
export const agentDirOf = (ws: string, home?: string) => {
  const w = readState().workspaces[ws];

  return agentDir(ws, Object.keys(w?.repos ?? {}), home, agentOf(w));
};

/**
 * Whether `ws`'s agent has a conversation to `--continue`. Claude exits at once with "no conversation found" when
 * there is none, so a first launch, or a relaunch of a workspace that never got a message, must start fresh. agy
 * starts afresh by itself when it has nothing to continue.
 */
export const canResume = (ws: string, home?: string) => {
  const w = readState().workspaces[ws];

  return agentOf(w) === AgentKind.Agy || hasTranscript(agentDirOf(ws, home), home);
};

/**
 * Workspaces and orchestration tabs with a Claude transcript to resume. Reads the disk, so callers pass the
 * result to `layoutSpecs`.
 */
export function resumable(workspaces: string[], home?: string, agentDirs: Readonly<Record<string, string>> = {}, agyWorkspaces: ReadonlySet<string> = new Set()): Set<string> {
  return new Set([
    // agy keeps its conversations in its own store, and its --continue starts afresh when there is none
    ...workspaces.filter((ws) => agyWorkspaces.has(ws) || hasTranscript(agentDirs[ws] ?? wsDir(ws), home)),
    ...ORCHESTRATION_TABS.filter((t) => !t.pane && hasTranscript(t.dir(), home)).map((t) => t.tab),
  ]);
}

/** The root `tmux-conf`, resolved; a root config that does not load leaves it out, so it never stops the session from starting. */
function tmuxInclude(): string | undefined {
  try {
    const configured = loadRootLayers().tmuxConf;

    return configured === undefined ? undefined : expandRootDir(configured);
  } catch (e) {
    process.stderr.write(`overbridge: ${errorMessage(e)}; not sourcing tmux-conf\n`);

    return undefined;
  }
}

/** The generated tmux command script `up` sources, and the server `conf` it starts with. */
export interface LayoutChoice {
  text: string;
  conf: string;
}

/** The layout `up` would use: always the generated script, since tmux has no layout file. */
export function chooseLayout(workspaces: string[], self: string[], session = sessionName()): LayoutChoice {
  const agentDirs = Object.fromEntries(workspaces.map((ws) => [ws, agentDirOf(ws)]));
  const state = readState();
  const agyWorkspaces = new Set(workspaces.filter((ws) => agentOf(state.workspaces[ws]) === AgentKind.Agy));
  const opts = { resume: resumable(workspaces, undefined, agentDirs, agyWorkspaces), sidebarWidth: sidebarWidth(), agentDirs };

  return { text: layoutScript(session, layoutSpecs(workspaces, self, opts)), conf: tmuxConf(self, leaderOrDefault(), tmuxInclude()) };
}
