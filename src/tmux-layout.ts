import type { PaneSpec, TabSpec } from "./layout";
import { DEFAULT_LEADER, type Leader, tmuxLeaderLines } from "./leader";
import { SIDEBAR_PERCENT } from "./pane-widths";
import { shellQuote } from "./util";

/**
 * tmux events after which the widths are re-fitted: a client attaching or resizing, a pane opening or closing, and a tab
 * being shown (a tab opened while detached keeps its 80 columns until then, and tmux resizes it proportionally).
 * Each run changes only what differs, so none of them churns the layout.
 */
const FIT_HOOKS = ["client-attached", "client-resized", "client-session-changed", "after-select-window", "after-split-window", "after-kill-pane", "after-new-window"];

/** The border text of a pane with a border status: its title in bold between corners, as the Workspaces frame has it. */
const BORDER_FORMAT = "╭─ #[bold]#{pane_title}#[nobold] ─╮";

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

/** One argument in tmux's own command syntax: double quotes, escaping `\`, `"` and `$`. */
export const tmuxQuote = (s: string) => `"${s.replace(/[\\"$]/g, "\\$&")}"`;

export const tmuxLine = (cmd: TmuxCommand) => cmd.map(tmuxQuote).join(" ");

/**
 * The tmux script `overbridge layout` prints and `up` sources: the first tab creates the session, the others follow,
 * then the first is selected. Windows are addressed by index, which `base-index 0` in `tmuxConf` makes the tab's
 * position. A pure function of its arguments.
 */
export function layoutScript(session: string, tabs: TabSpec[]): string {
  if (!tabs.length) return "";
  const cmds = tabs.flatMap((t, i) => [tabOpen(session, t, { first: i === 0 }), ...tabFill(`${session}:${i}`, t)]);

  return `${[...cmds, ["select-window", "-t", `${session}:0`]].map(tmuxLine).join("\n")}\n`;
}

/**
 * The wheel over a pane. An app that asked for the mouse (a full-screen Claude, `less --mouse`) gets the event. Else an
 * alternate-screen app (the diff pager) gets arrow keys, three lines a notch, since tmux would otherwise enter copy mode
 * on a screen with no history; any other pane scrolls its history in copy mode.
 */
const WHEEL_BINDINGS = (["Up", "Down"] as const).map((dir) => {
  const key = `Wheel${dir}Pane`;
  const copy = dir === "Up" ? "copy-mode -e ; send-keys -X -N 3 scroll-up" : "send-keys -M";

  return `bind -n ${key} if -F -t = "#{||:#{mouse_any_flag},#{pane_in_mode}}" "send-keys -M" "if -F -t = '#{alternate_on}' 'send-keys -N 3 ${dir}' '${copy}'"`;
});

/**
 * The server config: no prefix and no status bar (so no key is taken from the apps), the mouse on, extended keys
 * forwarded so Shift+Enter and Ctrl+Enter reach Claude, pane titles left to overbridge, and truecolour. The only
 * bindings are the root-table Alt keys that run the CLI's `go` and `next`, and the leader chord (Ctrl+Space by default),
 * which opens a key table whose keys run `overbridge top press`. `include` (the root `tmux-conf`, resolved) is sourced last,
 * quietly, so the user's own lines can add bindings or override these, and a missing file is no error. `base-index 0` is
 * set again after it: `layoutScript` addresses tabs by index from 0, so a personal `base-index 1` would scramble the layout.
 */
export function tmuxConf(self: string[], leader: Leader | null = DEFAULT_LEADER, include?: string): string {
  const cmd = self.map(shellQuote).join(" ");
  const go = (arg: string) => `run-shell -b ${tmuxQuote(`${cmd} go ${arg}`)}`;

  return `${[
    "set -g base-index 0",
    "set -g prefix None",
    "unbind C-b",
    "set -g status off",
    "set -g mouse on",
    // an app's OSC 52 (the diff viewer copies a selection that way) reaches the terminal's clipboard
    "set -g set-clipboard on",
    "set -s extended-keys always",
    "set -as terminal-features 'xterm*:extkeys'",
    "set -g allow-set-title off",
    "set -g default-terminal tmux-256color",
    "set -as terminal-overrides ',*:RGB'",
    // each framed pane gets its title set into the border above it, in the Workspaces frame's grey. The status is set per pane
    // (`titled`), so the sidebar, the top panel and a tab's self-framed panes keep their rows
    "set -g pane-border-style fg=brightblack",
    "set -g pane-active-border-style fg=brightblack",
    "set -g pane-border-lines single",
    `set -g pane-border-format ${tmuxQuote(BORDER_FORMAT)}`,
    "set -g escape-time 10",
    // no dragging a border with the mouse, and `widths` puts the sidebar (a quarter) and the Claude and diff panes
    // (an even split of the rest) back whenever a client attaches or resizes or a pane opens or closes
    "unbind -n MouseDrag1Border",
    ...FIT_HOOKS.map((hook) => `set-hook -g ${hook} ${tmuxQuote(`run-shell -b ${tmuxQuote(`${cmd} widths`)}`)}`),
    ...WHEEL_BINDINGS,
    ...Array.from({ length: 9 }, (_, i) => `bind -n M-${i + 1} ${go(String(i + 1))}`),
    `bind -n M-, ${go("prev")}`,
    `bind -n M-. ${go("next")}`,
    `bind -n M-w run-shell -b ${tmuxQuote(`${cmd} next`)}`,
    ...(leader ? tmuxLeaderLines(self, leader) : []),
    ...(include ? [`source-file -q ${tmuxQuote(include)}`, "set -g base-index 0"] : []),
  ].join("\n")}\n`;
}
