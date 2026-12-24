//! The tmux server config `overbridge up` starts the server with.

use ob_shellview::shell_quote;

use crate::script::{Leader, quote, quote_escaping};

/// tmux events after which the widths are re-fitted; each run changes only what differs, so none churns the layout.
const FIT_HOOKS: [&str; 7] = [
    "client-attached",
    "client-resized",
    "client-session-changed",
    "after-select-window",
    "after-split-window",
    "after-kill-pane",
    "after-new-window",
];

/// A pane border title in bold between corners, as the Workspaces frame has it.
const BORDER_FORMAT: &str = "╭─ #[bold]#{pane_title}#[nobold] ─╮";

const TABLE: &str = "overbridge";

/// How many tabs `Alt+<digit>` reaches.
const DIGIT_TABS: u32 = 9;

/// An app that asked for the mouse gets the wheel; else an alternate-screen app (the diff pager) gets arrow keys, three lines a notch;
/// any other pane scrolls its history in copy mode.
fn wheel_binding(direction: &str, copy: &str) -> String {
    format!(
        "bind -n Wheel{direction}Pane if -F -t = \"#{{||:#{{mouse_any_flag}},#{{pane_in_mode}}}}\" \"send-keys -M\" \"if -F -t = '#{{alternate_on}}' 'send-keys -N 3 {direction}' '{copy}'\""
    )
}

/// tmux's name for the leader: `C-Space`, `M-x`.
fn leader_key(leader: &Leader) -> String {
    format!(
        "{}-{}",
        if leader.ctrl { "C" } else { "M" },
        if leader.key == "space" {
            "Space"
        } else {
            leader.key.as_str()
        }
    )
}

/// Binds the leader chord to the `overbridge` key table, where each of `press_keys` runs `top press`.
fn leader_lines(command: &str, leader: &Leader, press_keys: &str) -> Vec<String> {
    let mut lines = vec![format!(
        "bind -n {} switch-client -T {TABLE}",
        leader_key(leader)
    )];

    lines.extend(press_keys.chars().map(|key| {
        let run = quote_escaping(
            &format!("{command} top press {key}"),
            &['\\', '"', '$', '`'],
        );

        format!("bind -T {TABLE} {key} run-shell -b {run}")
    }));
    lines
}

/// No prefix, no status bar, mouse on, extended keys forwarded, truecolour.
///
/// No key is taken from the apps, so Shift+Enter and Ctrl+Enter reach Claude; pane titles are left to overbridge. The only bindings
/// are the root-table Alt keys that run the CLI's `go` and `next`, and the leader chord, if any. `own` is the program that runs
/// overbridge. `include` (the root `tmux-conf`, resolved) is sourced last and quietly, so the user's lines can add or override
/// bindings and a missing file is no error. `base-index 0` is set again after it because the layout script addresses tabs from 0.
#[must_use]
pub fn conf(
    own: &[String],
    leader: Option<&Leader>,
    press_keys: &str,
    include: Option<&str>,
) -> String {
    let command = own
        .iter()
        .map(|word| shell_quote(word))
        .collect::<Vec<_>>()
        .join(" ");
    let go = |word: &str| format!("run-shell -b {}", quote(&format!("{command} go {word}")));
    let mut lines: Vec<String> = [
        "set -g base-index 0",
        "set -g prefix None",
        "unbind C-b",
        "set -g status off",
        "set -g mouse on",
        "set -g set-clipboard on",
        "set -s extended-keys always",
        "set -as terminal-features 'xterm*:extkeys'",
        "set -g allow-set-title off",
        "set -g default-terminal tmux-256color",
        "set -as terminal-overrides ',*:RGB'",
        "set -g pane-border-style fg=brightblack",
        "set -g pane-active-border-style fg=blue",
        "set -g pane-border-lines single",
    ]
    .iter()
    .map(|line| (*line).to_owned())
    .collect();

    lines.push(format!(
        "set -g pane-border-format {}",
        quote(BORDER_FORMAT)
    ));
    lines.push("set -g escape-time 10".to_owned());
    lines.push("unbind -n MouseDrag1Border".to_owned());
    lines.extend(FIT_HOOKS.iter().map(|hook| {
        format!(
            "set-hook -g {hook} {}",
            quote(&format!(
                "run-shell -b {}",
                quote(&format!("{command} widths"))
            ))
        )
    }));
    lines.push(wheel_binding(
        "Up",
        "copy-mode -e ; send-keys -X -N 3 scroll-up",
    ));
    lines.push(wheel_binding("Down", "send-keys -M"));
    lines.extend(
        (1..=DIGIT_TABS).map(|digit| format!("bind -n M-{digit} {}", go(&digit.to_string()))),
    );
    lines.push(format!("bind -n M-, {}", go("prev")));
    lines.push(format!("bind -n M-. {}", go("next")));
    lines.push(format!(
        "bind -n M-w run-shell -b {}",
        quote(&format!("{command} next"))
    ));

    if let Some(chord) = leader {
        lines.extend(leader_lines(&command, chord, press_keys));
    }
    if let Some(path) = include.filter(|path| !path.is_empty()) {
        lines.push(format!("source-file -q {}", quote(path)));
        lines.push("set -g base-index 0".to_owned());
    }

    format!("{}\n", lines.join("\n"))
}
