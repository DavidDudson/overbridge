import type { PaneSpec, TabSpec } from "./layout";
import { SIDEBAR_PERCENT } from "./pane-widths";
import { shellQuote } from "./util";

/** A tmux command as argv, without the leading `tmux`. */
export type TmuxCommand = string[];

const word = (p: PaneSpec) => p.command.map(shellQuote).join(" ");

/**
 * The command that opens `t`'s window. `first` makes it the session's first window (`new-session`) instead of adding
 * one after the others. `printId` asks tmux to print the new window's id, for a caller that runs the rest as argv.
 */
export function tabOpen(session: string, t: TabSpec, opts: { first: boolean; printId?: boolean }): TmuxCommand {
  const id = opts.printId ? ["-P", "-F", "#{window_id}"] : [];

  return opts.first
    ? ["new-session", "-d", ...id, "-s", session, "-n", t.name, "-c", t.main.cwd, word(t.main)]
    : ["new-window", "-d", ...id, "-t", `${session}:`, "-n", t.name, "-c", t.main.cwd, word(t.main)];
}

/**
 * The commands that fill the window `win` after `tabOpen`: the main pane is the agent; the top panel is split above
 * it and the sidebar is split full-height at the left (`SIDEBAR_PERCENT` of the window), each titled while it is the
 * active pane, so no pane id is needed. The sidebar ends up focused. `win` is a window id or index, never a name: tmux reads
 * `=@root` as a window id and finds nothing, and orchestration tabs are named `@...`.
 */
export function tabFill(win: string, t: TabSpec): TmuxCommand[] {
  const title = (p: PaneSpec): TmuxCommand => ["select-pane", "-t", win, "-T", p.name];
  // the pane's border row carries its title, for the panes that are framed
  const titled = (p: PaneSpec): TmuxCommand[] => (p.frame ? [["set-option", "-p", "-t", win, "pane-border-status", "top"]] : []);

  // with a side pane the top panel spans both (`-f`), and the side split comes first so it targets the main pane
  const side: TmuxCommand[] = t.side
    ? [["split-window", "-h", "-l", "50%", "-t", win, "-c", t.side.cwd, word(t.side)], title(t.side), ...titled(t.side), ["select-pane", "-t", win, "-L"]]
    : [];

  // the turns panel is split above the agent (`-b`), after the side split so the agent column is what is divided; the agent stays active
  const turns: TmuxCommand[] = t.turns
    ? [["split-window", "-b", "-v", "-l", t.turns.size !== undefined ? String(t.turns.size) : `${t.turns.percent ?? 35}%`, "-t", win, "-c", t.turns.cwd, word(t.turns)], title(t.turns), ...titled(t.turns), ["select-pane", "-t", win, "-D"]]
    : [];

  return [
    title(t.main),
    ...titled(t.main),
    ...side,
    ...turns,
    ...(t.top ? [["split-window", ...(t.side ? ["-f"] : []), "-b", "-v", "-l", String(t.top.size ?? 5), "-t", win, "-c", t.top.cwd, word(t.top)], title(t.top)] : []),
    ["split-window", "-f", "-b", "-h", "-l", `${SIDEBAR_PERCENT}%`, "-t", win, "-c", t.sidebar.cwd, word(t.sidebar)],
    title(t.sidebar),
  ];
}
