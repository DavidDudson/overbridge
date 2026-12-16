//! A tab as data and the tmux commands that open and fill it (`src/tmux-layout.ts`, `TabSpec` in `src/layout.ts`).

use crate::tmux::{quote_all, strings};
use crate::widths::SIDEBAR_PERCENT;

/// A tmux command as argv, without the leading `tmux`.
pub type TmuxCommand = Vec<String>;

/// Whether a tab opened in the running session takes focus or leaves it where it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabFocus {
    Foreground,
    Background,
}

/// One pane of a tab: a command in a folder, with the title other code finds it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneSpec {
    pub name: String,
    pub cwd: String,
    /// The program and its arguments.
    pub command: Vec<String>,
    /// Columns (the sidebar) or rows (the top and turns panels); unset shares the rest.
    pub size: Option<u32>,
    /// Show the pane's title in a border above it.
    pub frame: bool,
    /// The pane's share of the pane it is split from, in percent; `size` is used when unset.
    pub percent: Option<u32>,
}

/// A tab: the sidebar down the left, and beside it the optional top panel over the main pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabSpec {
    pub name: String,
    pub focus: bool,
    pub sidebar: PaneSpec,
    pub top: Option<PaneSpec>,
    pub main: PaneSpec,
    /// A pane open to the main pane's right from the start: a workspace tab's diff.
    pub side: Option<PaneSpec>,
    /// A pane above the main pane from the start: a workspace tab's turns panel.
    pub turns: Option<PaneSpec>,
}

fn word(pane: &PaneSpec) -> String {
    quote_all(&pane.command)
}

/// The command that opens `t`'s window. `first` makes it the session's first window (`new-session`);
/// `print_id` asks tmux to print the new window's id.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the two flags are independent tmux options"
)]
#[must_use]
pub fn tab_open(session: &str, tab: &TabSpec, first: bool, print_id: bool) -> TmuxCommand {
    let id: &[&str] = if print_id {
        &["-P", "-F", "#{window_id}"]
    } else {
        &[]
    };
    let mut cmd = if first {
        strings(&["new-session", "-d"])
    } else {
        strings(&["new-window", "-d"])
    };

    cmd.extend(strings(id));

    if first {
        cmd.extend(strings(&["-s", session]));
    } else {
        cmd.extend(strings(&["-t", &format!("{session}:")]));
    }

    cmd.extend(strings(&[
        "-n",
        &tab.name,
        "-c",
        &tab.main.cwd,
        &word(&tab.main),
    ]));
    cmd
}

fn title(win: &str, pane: &PaneSpec) -> TmuxCommand {
    strings(&["select-pane", "-t", win, "-T", &pane.name])
}

fn titled(win: &str, pane: &PaneSpec) -> Vec<TmuxCommand> {
    if pane.frame {
        vec![strings(&[
            "set-option",
            "-p",
            "-t",
            win,
            "pane-border-status",
            "top",
        ])]
    } else {
        Vec::new()
    }
}

/// The commands that fill the window `win` (an id or index, never a name) after `tab_open`.
#[must_use]
pub fn tab_fill(win: &str, tab: &TabSpec) -> Vec<TmuxCommand> {
    let mut out = vec![title(win, &tab.main)];
    out.extend(titled(win, &tab.main));

    if let Some(side) = &tab.side {
        out.push(strings(&[
            "split-window",
            "-h",
            "-l",
            "50%",
            "-t",
            win,
            "-c",
            &side.cwd,
            &word(side),
        ]));
        out.push(title(win, side));
        out.extend(titled(win, side));
        out.push(strings(&["select-pane", "-t", win, "-L"]));
    }

    if let Some(turns) = &tab.turns {
        let size = turns.size.map_or_else(
            || format!("{}%", turns.percent.unwrap_or(35)),
            |part| part.to_string(),
        );

        out.push(strings(&[
            "split-window",
            "-b",
            "-v",
            "-l",
            &size,
            "-t",
            win,
            "-c",
            &turns.cwd,
            &word(turns),
        ]));
        out.push(title(win, turns));
        out.extend(titled(win, turns));
        out.push(strings(&["select-pane", "-t", win, "-D"]));
    }

    if let Some(top) = &tab.top {
        let mut split = strings(&["split-window"]);

        if tab.side.is_some() {
            split.push("-f".to_owned());
        }

        split.extend(strings(&[
            "-b",
            "-v",
            "-l",
            &top.size.unwrap_or(5).to_string(),
            "-t",
            win,
            "-c",
            &top.cwd,
            &word(top),
        ]));
        out.push(split);
        out.push(title(win, top));
    }

    out.push(strings(&[
        "split-window",
        "-f",
        "-b",
        "-h",
        "-l",
        &format!("{SIDEBAR_PERCENT}%"),
        "-t",
        win,
        "-c",
        &tab.sidebar.cwd,
        &word(&tab.sidebar),
    ]));
    out.push(title(win, &tab.sidebar));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn pane(name: &str, cwd: &str, command: &str) -> PaneSpec {
        PaneSpec {
            name: name.to_owned(),
            cwd: cwd.to_owned(),
            command: strings(&[command]),
            size: None,
            frame: false,
            percent: None,
        }
    }

    fn spec() -> TabSpec {
        TabSpec {
            name: "w".to_owned(),
            focus: true,
            sidebar: pane("sidebar", "/s", "sb"),
            top: None,
            main: pane("w · claude", "/w", "claude"),
            side: None,
            turns: None,
        }
    }

    fn joined(cmds: &[TmuxCommand]) -> Vec<String> {
        cmds.iter().map(|cmd| cmd.join(" ")).collect()
    }

    #[test]
    fn open_commands() {
        assert_eq!(
            tab_open("ob", &spec(), false, true).join(" "),
            "new-window -d -P -F #{window_id} -t ob: -n w -c /w claude"
        );
        assert_eq!(
            tab_open("ob", &spec(), true, false).join(" "),
            "new-session -d -s ob -n w -c /w claude"
        );
    }

    #[test]
    fn fill_of_a_bare_tab() {
        assert_eq!(
            joined(&tab_fill("@1", &spec())),
            vec![
                "select-pane -t @1 -T w · claude",
                "split-window -f -b -h -l 25% -t @1 -c /s sb",
                "select-pane -t @1 -T sidebar",
            ]
        );
    }

    #[test]
    fn fill_of_a_full_tab() {
        let mut tab = spec();
        let mut side = pane("d", "/d", "diff");
        side.frame = true;
        tab.side = Some(side);
        tab.turns = Some(pane("t", "/t", "turns"));
        tab.top = Some(pane("top", "/top", "top"));

        assert_eq!(
            joined(&tab_fill("@1", &tab)),
            vec![
                "select-pane -t @1 -T w · claude",
                "split-window -h -l 50% -t @1 -c /d diff",
                "select-pane -t @1 -T d",
                "set-option -p -t @1 pane-border-status top",
                "select-pane -t @1 -L",
                "split-window -b -v -l 35% -t @1 -c /t turns",
                "select-pane -t @1 -T t",
                "select-pane -t @1 -D",
                "split-window -f -b -v -l 5 -t @1 -c /top top",
                "select-pane -t @1 -T top",
                "split-window -f -b -h -l 25% -t @1 -c /s sb",
                "select-pane -t @1 -T sidebar",
            ]
        );
    }
}
