//! Screens, chords and list keys come from the tables that bind them. A pane's keys are rows here; a test presses every key on
//! each pane and fails on a row it does not take or a key with no row. The chunk view and the composer take any key as their
//! own or as text, so their rows are checked by hand.

use ob_gui_api::{WORKSPACE_LIST, action_commands};

use crate::chords::CHORDS;
use crate::controller::{
    CLEAN_UP_KEY, DIFF_KEY, HISTORY_KEYS, MORE_COMMAND, MORE_KEY, OPEN_PALETTE, SHELL_KEY,
    TOGGLE_BROWSER_COMMAND, TOGGLE_BROWSER_KEY, TOGGLE_SIDEBAR_COMMAND, TOGGLE_SIDEBAR_KEY,
};
use crate::more_menu::More;
use crate::pr_header::HeaderAction;
use crate::screens::{SCREENS, key_label};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Window,
    Chords,
    List,
    Work,
    Ticket,
    Reviews,
    Finish,
    Requests,
    Running,
    Repos,
    Perf,
    Checks,
    Finished,
    Audit,
    Armada,
    Changelog,
    Settings,
    Welcome,
    Top,
    Turns,
    Diff,
    LocalReview,
    Chunks,
    Proposals,
    Composer,
    Artifacts,
    Findings,
    Browser,
}

struct Row {
    keys: &'static [&'static str],
    does: &'static str,
}

const fn row(keys: &'static [&'static str], does: &'static str) -> Row {
    Row { keys, does }
}

const DOWN: Row = row(&["j", "down"], "Move down");
const UP: Row = row(&["k", "up"], "Move up");
const CLOSE: Row = row(&["q"], "Close");

const WORK: &[Row] = &[
    DOWN,
    UP,
    row(&["s"], "Sort by epic, priority or ticket"),
    row(&["<", "["], "Sort by the column to the left"),
    row(&[">", "]"], "Sort by the column to the right"),
    row(&["S"], "Reverse the sort"),
    row(&["r"], "Refresh boards"),
    row(&["x"], "Silence or un-silence"),
    row(&["o"], "Open in browser"),
    row(
        &["enter"],
        "Read the ticket full screen; Backspace goes back there",
    ),
    row(&["n"], "Start loop on the ticket"),
    row(&["m"], "Levels and matches"),
    row(&["e"], "Group by repo, nothing or epic"),
    row(
        &["v"],
        "Show the list, graph, Kanban board or held workspaces",
    ),
    row(&["h", "l", "left", "right"], "Move between Kanban columns"),
    row(&["+", "=", "-"], "Zoom the graph"),
    row(&["0"], "Fit the graph"),
    row(&["t"], "Switch the graph between tasks and epics"),
    row(&["g"], "First row, or the graph's next initiative"),
    row(&["G"], "Last row"),
    row(
        &["z"],
        "Fold or reopen the group, or thaw the held workspace",
    ),
    row(&["Z"], "Fold or unfold all groups"),
    row(&["/"], "Filter"),
    row(&["1"], "High and up"),
    row(&["2"], "Can start"),
    row(&["3"], "Blocked"),
    row(&["4"], "Needs you"),
    row(&["5"], "Mine"),
    row(&["6"], "Re-approve"),
    row(&["7"], "Unresolved"),
    row(&["8"], "No owner"),
    CLOSE,
];
const TICKET: &[Row] = &[
    DOWN,
    UP,
    row(&[" "], "Page down"),
    row(&["n"], "Pick the next link"),
    row(&["p"], "Pick the previous link"),
    row(&["enter"], "Open the picked link"),
    row(&["backspace"], "Go back"),
    row(&["r"], "Read the ticket again"),
    row(&["o"], "Open in browser"),
    row(&["escape", "q"], "Close"),
];

const REVIEWS: &[Row] = &[
    DOWN,
    UP,
    row(&["g"], "First row"),
    row(&["G"], "Last row"),
    row(&["s"], "Sort"),
    row(&["x"], "Silence or un-silence"),
    row(&["o"], "Open on GitHub"),
    row(&["D"], "Full diff of the review"),
    row(&["b"], "Since your review or the whole diff"),
    row(&["h"], "Show or hide the PR's review threads"),
    row(&["p"], "Show or hide item names"),
    row(&["V"], "Mark the hunk or file viewed"),
    row(&["L"], "Only what is left since your last view"),
    row(&["/"], "Ask the agent about the change"),
    row(&["f"], "Move to or from the findings"),
    row(
        &["F"],
        "Finish the review: comment, approve, request changes or dismiss",
    ),
    row(&[" "], "Turn a finding on or off"),
    row(&["a"], "Turn every finding on or off"),
    row(&["c"], "Comment on the diff's line, or from the finding"),
    row(&["e"], "Edit your comment"),
    row(&["d"], "Discard your comment"),
    row(&["m"], "Edit the overall comment"),
    row(&["w"], "Ask the agent to write the overall comment"),
    row(&["escape"], "Leave the findings"),
    row(
        &["enter"],
        "Open the review workspace, or your PR on GitHub",
    ),
    row(&[" "], "Show or fold your stack"),
    row(&["r"], "Read the list from GitHub again"),
    row(&["m"], "Merge the PR, pressed twice"),
    row(&["y"], "Mark a draft ready"),
    row(&["u"], "Update a branch that is behind"),
    row(&["R"], "Rerun failed checks"),
    row(&["A"], "Turn auto-merge on or off"),
    row(&["w"], "Watch or pause the PR"),
    row(&["W"], "Wake the PR's workspace"),
    CLOSE,
];
const FINISH: &[Row] = &[
    row(&["c"], "Choose comment"),
    row(&["a"], "Choose approve"),
    row(&["r"], "Choose request changes"),
    row(&["d"], "Choose dismiss"),
    row(&["f"], "Send anyway when the PR has moved"),
    row(&["enter"], "Send the choice"),
    row(&["escape"], "Back"),
];
const PERF: &[Row] = &[
    DOWN,
    UP,
    row(&["g"], "First row"),
    row(&["G"], "Last row"),
    row(&["<", ">"], "Sort column"),
    row(&["S"], "Reverse the sort"),
    row(&["enter"], "Open the section's view"),
    row(&["/"], "Filter rows"),
    row(&["x"], "Problems only"),
    row(&["t"], "Slow threshold"),
    row(&["v"], "Next view"),
    row(&["w"], "Next window"),
    row(&[" "], "Open or close a process group"),
    row(&["t"], "Open or close all process groups"),
    row(&["b"], "By workspace or repo; split the trends by repo"),
    row(&["p"], "Trends: turns per PR or per workspace"),
    row(&["K"], "Move the check up"),
    row(&["J"], "Move the check down"),
    row(&["T"], "Move the check to the top"),
    row(&["B"], "Move the check to the bottom"),
    row(&["d"], "Kill the check"),
    row(&["y"], "Confirm the kill"),
    row(&["n"], "Keep the check"),
    row(&["r"], "Refresh"),
    row(&["tab"], "Next findings table or call filter"),
    CLOSE,
];
const CHECKS: &[Row] = &[
    DOWN,
    UP,
    row(&["g"], "First row"),
    row(&["G"], "Last row"),
    row(&["v"], "Next view"),
    row(&[">", "]"], "Sort by the next column"),
    row(&["<", "["], "Sort by the previous column"),
    row(&["S"], "Flip the sort"),
    row(&["r"], "Refresh"),
    row(&["w"], "Next time window"),
    row(
        &["b"],
        "Split the graphs, or change how commands are grouped",
    ),
    row(&["/"], "Next filter"),
    row(&["t"], "Next filter threshold"),
    row(&["K"], "Move a waiting check up"),
    row(&["J"], "Move it down"),
    row(&["T"], "Move it to the top"),
    row(&["B"], "Move it to the bottom"),
    row(&["d"], "Kill the check, then y"),
    CLOSE,
];
const REQUESTS: &[Row] = &[
    DOWN,
    UP,
    row(&["g"], "First row"),
    row(&["G"], "Last row"),
    row(&["a"], "Approve once"),
    row(&["w"], "Approve for the workspace"),
    row(&["d"], "Deny"),
    row(&["N"], "Deny with a note; enter sends it"),
    row(&["e"], "Edit an asked command; enter keeps it"),
    row(&["o"], "Open a handed command's sign-in page"),
    row(&["s"], "Stop a handed command"),
    row(&["y"], "Confirm"),
    row(&["escape"], "Cancel"),
    CLOSE,
];
const RUNNING: &[Row] = &[
    DOWN,
    UP,
    row(&["enter"], "Open its address"),
    row(&["r"], "Restart it"),
    row(&["l"], "Open its whole log"),
    row(&["s"], "Start or stop"),
    row(&["g"], "Go to the workspace or repo"),
    row(&["x"], "Stop leftover apps"),
    row(&["1", "2", "3", "4", "5", "6"], "Toggle a filter chip"),
    row(&["<", ">"], "Sort by column"),
    row(&["S"], "Reverse the sort"),
    CLOSE,
];
const PROPOSALS: &[Row] = &[
    row(&["["], "Previous proposal"),
    row(&["]"], "Next proposal"),
    row(&["j", "down"], "Scroll the diff down"),
    row(&["k", "up"], "Scroll the diff up"),
    row(&["J"], "Next change"),
    row(&["K"], "Previous change"),
    row(&["a"], "Approve"),
    row(&["Y"], "Approve all of the workspace"),
    row(&["d"], "Deny"),
    row(
        &["e"],
        "Edit the reply (enter saves), or apply and open the editor",
    ),
    row(&["c"], "Ask for a change; enter sends it"),
    row(&["n"], "Note on the selected line; enter keeps it"),
    row(&["x"], "Discard the line's note"),
    row(&["y"], "Confirm"),
    row(&["escape"], "Back"),
    CLOSE,
];
const TOP: &[Row] = &[
    row(&["r"], "Refresh"),
    row(
        &["1", "2", "3", "4", "5", "6", "7", "8", "9"],
        "Press a button",
    ),
];
const TURNS: &[Row] = &[
    DOWN,
    UP,
    row(&["g"], "First row"),
    row(&["G"], "Last row"),
    row(&["l", "right"], "Unfold"),
    row(&["h", "left"], "Fold"),
    row(&[" "], "Show or hide its files"),
    row(&["enter", "d"], "Show its diff"),
    row(&["e"], "Open the file in the editor"),
    row(&["a"], "Show all turns or the latest three"),
    row(&["t"], "Category totals"),
    row(&["m"], "Diff: focused or everything"),
    row(&["c"], "Diff: more context"),
    row(&["escape"], "Close"),
];
const DIFF: &[Row] = &[
    DOWN,
    UP,
    row(&["ctrl-d", "pagedown"], "Page down"),
    row(&["ctrl-u", "pageup"], "Page up"),
    row(&["g", "home"], "First line"),
    row(&["G", "end"], "Last line"),
    row(&["n"], "Next hunk"),
    row(&["N"], "Previous hunk"),
    row(&["]"], "Next file"),
    row(&["["], "Previous file"),
    row(&["l"], "File list; enter jumps, esc closes"),
    row(&["D"], "Full diff; D, q or esc closes it"),
    row(&["h"], "Show or hide the PR's review threads"),
    row(&["p"], "Show or hide item names"),
    row(&["V"], "Review: mark the hunk or file viewed"),
    row(&["L"], "Review: only what is left since your last view"),
    row(&["r"], "Reply to the thread under the cursor, else refresh"),
    row(&["S"], "Resolve the thread under the cursor"),
    row(&["z"], "Fold"),
    row(&["Z"], "Fold all"),
    row(&["e"], "Expand all"),
    row(&["m"], "Unified, split or word diff"),
    row(&["enter"], "Open or close a hidden file"),
    row(&["a"], "Diff: focused or everything"),
    row(&["c"], "Relaxed context"),
    row(&["v"], "Select lines"),
    row(&["y"], "Copy"),
    row(&["o"], "Edit the file"),
    row(&["f"], "Follow the agent"),
    row(&[","], "Older edit"),
    row(&["."], "Newer edit"),
    row(&["t"], "Change what is compared"),
    row(&["{"], "Older turn"),
    row(&["}"], "Newer turn"),
    row(&["s"], "Stage"),
    row(&["u"], "Unstage"),
    row(&["R"], "Revert"),
    row(&["i"], "Comment on the line"),
    row(&["I"], "Comment on the removed line"),
    row(&["x"], "Remove the line's comment"),
    row(&["X"], "Remove outdated comments"),
    row(&["ctrl-enter"], "Send the comments to the agent"),
];
const LOCAL_REVIEW: &[Row] = &[
    DOWN,
    UP,
    row(&["g"], "First row"),
    row(&["G"], "Last row"),
    row(&["enter"], "Review chunk by chunk"),
    row(&["z"], "Thaw"),
    row(&["d"], "Drop from the list"),
    row(&["r"], "Refresh"),
    CLOSE,
];
const CHUNKS: &[Row] = &[
    row(&["]"], "Next chunk"),
    row(&["["], "Previous chunk"),
    row(&["}"], "Next risky chunk"),
    row(&["{"], "Previous risky chunk"),
    row(&["g", "home"], "First chunk"),
    row(&["G", "end"], "Last chunk"),
    DOWN,
    UP,
    row(&[" "], "Page down"),
    row(&["c"], "Add a note"),
    row(&["V"], "Mark the chunk viewed"),
    row(&["L"], "Only what is left since your last view"),
    row(&["s"], "Send the notes"),
    row(&["y"], "Approve"),
    row(&["r"], "Refresh"),
    row(&["q", "escape"], "Back to the list"),
];
const BROWSER: &[Row] = &[
    row(&["c"], "Click an element of the page to comment on it"),
    row(&["ctrl-enter"], "Send the comments to the agent"),
    row(&["escape"], "Drop the comment, or stop picking"),
];

const ARTIFACTS: &[Row] = &[
    row(&["c"], "Click a paragraph to comment on it"),
    row(&["ctrl-enter"], "Send the comments to the agent"),
    row(
        &["y"],
        "Approve the waiting plan, after sending your comments",
    ),
    row(
        &["escape"],
        "Drop the comment, stop picking, or show the agent",
    ),
    row(&["C"], "Cinema: hide the agent"),
    row(&["F"], "Full: only a small bar stays"),
];

const FINDINGS: &[Row] = &[
    DOWN,
    UP,
    row(&["g"], "First finding"),
    row(&["G"], "Last finding"),
    row(&["<"], "Sort by the column to the left"),
    row(&[">"], "Sort by the column to the right"),
    row(&["S"], "Reverse the sort"),
    row(&[" "], "Keep or drop the finding"),
    row(&["a"], "Keep or drop all"),
    row(&["enter"], "Show its lines in the diff"),
    row(&["escape"], "Back to the agent"),
];

pub(crate) const ANSWER: &str = "1";
const COMPOSER: &[Row] = &[
    row(&["enter"], "Send"),
    row(&["shift-enter", "alt-enter"], "New line"),
    row(&["tab"], "Complete"),
    row(&["up", "down"], "Move, then history"),
    row(&["ctrl-a", "home"], "Start of the line"),
    row(&["ctrl-e", "end"], "End of the line"),
    row(&["ctrl-w"], "Delete the word"),
    row(&["ctrl-u"], "Delete the line"),
    row(&["escape"], "Clear"),
];

const FINISHED: &[Row] = &[DOWN, UP, row(&["d"], "Open the whole diff"), CLOSE];
const ARMADA: &[Row] = &[
    DOWN,
    UP,
    row(&["s"], "Show the summary or the work"),
    row(&["v"], "Show the diagram or the list"),
    CLOSE,
];
const REPOS: &[Row] = &[CLOSE];
const AUDIT: &[Row] = &[CLOSE];
const WELCOME: &[Row] = &[row(&["enter"], "Go to the next page"), CLOSE];
const CHANGELOG: &[Row] = &[
    row(&["left"], "Show what's new"),
    row(&["right"], "Show the release notes"),
    CLOSE,
];

const SETTINGS: &[Row] = &[
    row(&["/"], "Find a setting"),
    row(&["ctrl-s"], "Save the changes"),
    CLOSE,
];

/// Listed after the window's own groups.
const PANES: [(Place, &str, &[Row]); 25] = [
    (Place::Work, "Work", WORK),
    (Place::Ticket, "Ticket reader", TICKET),
    (Place::Reviews, "Reviews", REVIEWS),
    (Place::Finish, "Finish review", FINISH),
    (Place::Requests, "Requests", REQUESTS),
    (Place::Running, "Running", RUNNING),
    (Place::Repos, "Repos", REPOS),
    (Place::Perf, "Perf", PERF),
    (Place::Checks, "Checks", CHECKS),
    (Place::Finished, "Finished", FINISHED),
    (Place::Audit, "Audit", AUDIT),
    (Place::Armada, "Armada", ARMADA),
    (Place::Changelog, "Changelog", CHANGELOG),
    (Place::Settings, "Settings", SETTINGS),
    (Place::Welcome, "Welcome", WELCOME),
    (Place::Top, "Top pane", TOP),
    (Place::Turns, "Turns", TURNS),
    (Place::Diff, "Diff", DIFF),
    (Place::LocalReview, "Local review", LOCAL_REVIEW),
    (Place::Chunks, "Local review · chunks", CHUNKS),
    (Place::Proposals, "Proposals", PROPOSALS),
    (Place::Composer, "Chat composer", COMPOSER),
    (Place::Artifacts, "Artifacts", ARTIFACTS),
    (Place::Findings, "Findings", FINDINGS),
    (Place::Browser, "Browser", BROWSER),
];

pub(crate) struct Binding {
    /// What pressing the row means, as the keymap writes it.
    pub(crate) key: String,
    /// As shown.
    pub(crate) keys: String,
    pub(crate) does: String,
    pub(crate) header: bool,
}

pub(crate) struct Group {
    pub(crate) place: Place,
    pub(crate) title: &'static str,
    pub(crate) rows: Vec<Binding>,
}

fn binding(key: &str, keys: String, does: &str) -> Binding {
    Binding {
        key: key.to_owned(),
        keys,
        does: does.to_owned(),
        header: false,
    }
}

fn shown(key: &str) -> String {
    match key {
        " " => "space".to_owned(),
        "escape" => "esc".to_owned(),
        chord if chord.len() > 1 && chord.contains('-') => key_label(chord),
        other => other.to_owned(),
    }
}

fn pane_row(row: &Row) -> Binding {
    let keys = match row.keys {
        [first, .., last] if row.keys.len() > 4 => format!("{first}-{last}"),
        keys => keys
            .iter()
            .map(|key| shown(key))
            .collect::<Vec<_>>()
            .join(" "),
    };

    binding(
        row.keys.first().copied().unwrap_or_default(),
        keys,
        row.does,
    )
}

fn window(leader: Option<&str>) -> Group {
    let screens = SCREENS
        .iter()
        .map(|row| binding(row.key, key_label(row.key), row.label));
    let mut rows: Vec<_> = screens.collect();
    rows.push(binding(
        OPEN_PALETTE,
        key_label(OPEN_PALETTE),
        "Command palette",
    ));
    rows.push(binding("?", "?".to_owned(), "Keyboard shortcuts"));
    rows.push(binding(
        ANSWER,
        "1-9".to_owned(),
        "Answer a question in the thread",
    ));
    if let Some(leader) = leader {
        rows.push(binding(
            leader,
            key_label(leader),
            "Prefix for top button keys",
        ));
        rows.push(binding(
            TOGGLE_BROWSER_COMMAND,
            format!("{} {TOGGLE_BROWSER_KEY}", key_label(leader)),
            "Show or hide the browser",
        ));
        rows.push(binding(
            "browser-stop",
            "esc".to_owned(),
            "Take the browser back from the agent, with its page focused",
        ));
        rows.push(binding(
            TOGGLE_SIDEBAR_COMMAND,
            format!("{} {TOGGLE_SIDEBAR_KEY}", key_label(leader)),
            "Collapse or expand the sidebar",
        ));
        rows.push(binding(
            MORE_COMMAND,
            format!("{} {MORE_KEY}", key_label(leader)),
            "Open the More menu",
        ));
        rows.extend(
            [
                ("leader:apps", "1-9", "Start or stop an app"),
                ("leader:links", "i p u w c", "Open a PR or link"),
                ("leader:diff", DIFF_KEY, "Show or hide the diff"),
                ("leader:shell", SHELL_KEY, "Show or hide the shell"),
                ("leader:clean-up", CLEAN_UP_KEY, "Clean up"),
            ]
            .map(|(id, key, does)| binding(id, format!("{} {key}", key_label(leader)), does)),
        );
        rows.extend(More::KEYED.into_iter().filter_map(|more| {
            let key = more.leader_key()?;
            let keys = format!("{} {key}", key_label(leader));
            let mut row = binding(more.id(), keys, more.title());
            row.header = true;
            Some(row)
        }));
        rows.extend(HeaderAction::ALL.into_iter().filter_map(|action| {
            let key = action.leader_key()?;
            let keys = format!("{} {key}", key_label(leader));
            let mut row = binding(action.id(), keys, action.title());
            row.header = true;
            Some(row)
        }));
    }

    Group {
        place: Place::Window,
        title: "Screens",
        rows,
    }
}

fn chords() -> Group {
    Group {
        place: Place::Chords,
        title: "Panes and tabs",
        rows: CHORDS
            .iter()
            .map(|chord| binding(chord.key, key_label(chord.key), chord.does))
            .chain([binding(
                "ctrl-o",
                key_label("ctrl-o"),
                "Agent view: show or hide the newest command's output",
            )])
            .collect(),
    }
}

fn list() -> Group {
    let mut rows: Vec<_> = WORKSPACE_LIST
        .into_iter()
        .zip(action_commands(&WORKSPACE_LIST))
        .map(|(action, command)| binding(action.key(), shown(action.key()), &command.title))
        .chain(
            HISTORY_KEYS
                .iter()
                .map(|(key, _, does)| binding(key, shown(key), does)),
        )
        .collect();
    rows.push(binding(
        "1",
        "1-3".to_owned(),
        "Start a suggested item, with no workspaces",
    ));

    Group {
        place: Place::List,
        title: "Workspace list",
        rows,
    }
}

/// The config's keys: the Work screen's, listed after Work's own, and the window's chords, after the built-in ones.
pub(crate) fn configured(
    work: &[(String, String)],
    prs: &[(String, String)],
    chords: &[(String, String)],
    fault: Option<&str>,
) -> Vec<Group> {
    let fault: Vec<_> = fault
        .map(|why| ("!".to_owned(), why.to_owned()))
        .into_iter()
        .collect();

    [
        (Place::Work, "Work · from config", work),
        (Place::Reviews, "PRs · from config", prs),
        (Place::Chords, "Bindings · not read", fault.as_slice()),
        (Place::Chords, "Chords · from config", chords),
    ]
    .into_iter()
    .filter(|(_, _, bound)| !bound.is_empty())
    .map(|(place, title, bound)| Group {
        place,
        title,
        rows: bound
            .iter()
            .map(|(key, label)| binding(key, shown(key), label))
            .collect(),
    })
    .collect()
}

/// The group for `here` is first, the rest in fixed order. `leader` is the button chord, when one is set.
pub(crate) fn groups(here: Place, leader: Option<&str>) -> Vec<Group> {
    let panes = PANES.iter().map(|(place, title, rows)| Group {
        place: *place,
        title,
        rows: rows.iter().map(pane_row).collect(),
    });
    let mut all: Vec<Group> = [window(leader), chords(), list()]
        .into_iter()
        .chain(panes)
        .collect();
    all.sort_by_key(|group| group.place != here);

    all
}

#[cfg(test)]
mod tests {
    use crate::artifact_comments::Comments;
    use crate::comment_set::{CommentSet, Pressed};
    use crate::view_mode::Mode;
    use std::collections::BTreeSet;

    use ob_gui_api::{Key, KeyOutcome, Modifiers, Pane, key_name};
    use ob_gui_diff::ReviewPane;
    use ob_gui_diff_gpui::{Command, command};
    use ob_gui_views::{
        ArmadaPane, ChangelogPane, ChecksPane, Fetch, FetchError, FindingsPane, FinishedPane,
        HeldPane, PerfPane, PerfView, ProposalsPane, PrsPane, RequestsPane, TopPane, TurnsPane,
        WorkView, WorklistPane,
    };
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::running::Running;

    /// Printable and named keys, plain and with Ctrl; letters and Tab also with Shift.
    fn presses() -> Vec<Key> {
        let named = [
            "space",
            "enter",
            "escape",
            "tab",
            "backspace",
            "delete",
            "up",
            "down",
            "left",
            "right",
            "home",
            "end",
            "pageup",
            "pagedown",
        ];
        let all = ('!'..='~')
            .filter(|letter| !letter.is_ascii_uppercase())
            .map(String::from)
            .chain(named.map(str::to_owned));

        all.flat_map(|name| {
            let shifted = name == "tab" || name.chars().all(|letter| letter.is_ascii_lowercase());
            [Modifiers::NONE, Modifiers::CTRL]
                .into_iter()
                .chain(shifted.then_some(Modifiers::SHIFT))
                .map(move |modifiers| Key {
                    name: name.clone(),
                    modifiers,
                })
        })
        .collect()
    }

    /// Includes `q` when the shell closes the pane on it.
    fn taken(closes: bool, takes: impl Fn(&Key) -> bool) -> BTreeSet<String> {
        presses()
            .iter()
            .filter(|key| takes(key))
            .map(key_name)
            .chain(closes.then(|| "q".to_owned()))
            .collect()
    }

    /// The list's own keys, the held review's and the screen's.
    fn reviews_takes(key: &Key) -> bool {
        PrsPane::default().key(key) == KeyOutcome::Consumed
            || held_takes(key)
            || (key.name == "d" && key.modifiers == Modifiers::SHIFT)
            || (key.name == "b" && key.modifiers == Modifiers::NONE)
            || (matches!(key.name.as_str(), "h" | "p") && key.modifiers == Modifiers::NONE)
            || (matches!(key.name.as_str(), "v" | "l") && key.modifiers == Modifiers::SHIFT)
    }

    fn findings_take(key: &Key) -> bool {
        let bare = key.modifiers == Modifiers::NONE;
        bare && matches!(key.name.as_str(), "enter" | "escape")
            || FindingsPane::default().key(key) == KeyOutcome::Consumed
    }

    /// With a comment unsent and picking on, so each key has something to do.
    fn browser_takes(key: &Key) -> bool {
        let ws = "w".to_owned();
        let mut comments = CommentSet::<String, u8>::default();
        comments.toggle_picking();
        comments.write(&ws, 0, |_| false);
        for name in ["x", "enter"] {
            let typed = Key {
                name: name.to_owned(),
                modifiers: Modifiers::NONE,
            };
            comments.key(&ws, &typed, Some(name).filter(|name| name.len() == 1));
        }

        comments.key(&ws, key, None) != Pressed::Ignored
    }

    fn artifacts_take(key: &Key) -> bool {
        let id = ("w".to_owned(), "a".to_owned());
        let mut comments = Comments::default();
        comments.toggle_picking();
        comments.open(&id, &["block"], 0);
        for name in ["x", "enter"] {
            let typed = Key {
                name: name.to_owned(),
                modifiers: Modifiers::NONE,
            };
            comments.key(&id, &typed, Some(name).filter(|name| name.len() == 1));
        }

        comments.key(&id, key, None) != Pressed::Ignored
            || Mode::of_key(key).is_some()
            || crate::artifact_comments::approves(key)
    }

    fn held_takes(key: &Key) -> bool {
        struct Served;
        impl Fetch for Served {
            fn get(&self, _path: &str) -> Result<String, FetchError> {
                Ok(include_str!("../../../proto/fixtures/gui/gui-held.full.json").to_owned())
            }
        }
        let mut held = HeldPane::default();
        held.want(Some("w"));
        held.apply("w", &Served);
        held.key(&Key {
            name: "f".to_owned(),
            modifiers: Modifiers::NONE,
        });
        held.key(key) == KeyOutcome::Consumed
    }

    fn consumes<V>(pane: fn() -> Box<dyn Pane<V>>) -> impl Fn(&Key) -> bool {
        move |key| pane().key(key) == KeyOutcome::Consumed
    }

    fn consumes_once<V>(mut pane: Box<dyn Pane<V>>, key: &Key) -> bool {
        pane.key(key) == KeyOutcome::Consumed
    }

    fn perf_taken() -> BTreeSet<String> {
        let showing = |view| {
            move |key: &Key| {
                let mut pane = PerfPane::default();
                pane.show(view);
                consumes_once(Box::new(pane), key)
            }
        };
        taken(true, consumes(|| Box::new(PerfPane::default())))
            .into_iter()
            .chain(taken(false, showing(PerfView::Checks)))
            .chain(taken(false, showing(PerfView::Commands)))
            .chain(taken(false, showing(PerfView::Trends)))
            .chain(["y", "n"].map(str::to_owned))
            .collect()
    }

    fn work_takes(key: &Key) -> bool {
        let mut graph = WorklistPane::new();
        graph.show(WorkView::Graph);
        graph.set_epic_level(true);
        let mut board = WorklistPane::new();
        board.show(WorkView::Kanban);

        [WorklistPane::new(), graph, board]
            .iter_mut()
            .any(|pane| pane.key(key) == KeyOutcome::Consumed)
    }

    #[test]
    #[expect(clippy::too_many_lines, reason = "one case per place with keys")]
    fn a_pane_has_a_row_for_each_key_it_takes_and_no_other() {
        let cases = [
            (Place::Work, taken(true, work_takes)),
            (
                Place::Ticket,
                taken(false, |key| {
                    crate::shell::ticket_host::command(key).is_some()
                }),
            ),
            (Place::Reviews, taken(true, reviews_takes)),
            (
                Place::Requests,
                taken(true, consumes(|| Box::new(RequestsPane::new(false)))),
            ),
            (
                Place::Running,
                taken(true, |key| {
                    Running::default().key(key).0 == KeyOutcome::Consumed
                }),
            ),
            (Place::Repos, taken(true, |_| false)),
            (Place::Artifacts, taken(false, artifacts_take)),
            (Place::Findings, taken(false, findings_take)),
            (Place::Browser, taken(false, browser_takes)),
            (Place::Audit, taken(true, |_| false)),
            (
                Place::Changelog,
                taken(true, |key| {
                    ChangelogPane::default().key(key) == KeyOutcome::Consumed
                }),
            ),
            // enter and ctrl-s are keys the window takes, not ones a pane reads
            (Place::Welcome, ["enter", "q"].map(str::to_owned).into()),
            (
                Place::Settings,
                BTreeSet::from(["/", "ctrl-s", "q"].map(str::to_owned)),
            ),
            (Place::Perf, perf_taken()),
            (
                Place::Checks,
                taken(true, |key| {
                    let mut runs = ChecksPane::new();
                    runs.key(&Key {
                        name: "v".to_owned(),
                        modifiers: Modifiers::NONE,
                    });
                    ChecksPane::new().key(key) == KeyOutcome::Consumed
                        || runs.key(key) == KeyOutcome::Consumed
                }),
            ),
            (
                Place::Finished,
                taken(true, |key| {
                    FinishedPane::default().key(key) == KeyOutcome::Consumed
                }),
            ),
            (
                Place::Armada,
                taken(true, |key| {
                    ArmadaPane::default().key(key) == KeyOutcome::Consumed
                }),
            ),
            (
                Place::Top,
                taken(false, consumes(|| Box::new(TopPane::new("ws")))),
            ),
            (
                Place::Turns,
                taken(false, consumes(|| Box::new(TurnsPane::new("ws")))),
            ),
            (
                Place::Diff,
                taken(false, |key| {
                    command(key).is_some() || (key.name == "d" && key.modifiers == Modifiers::SHIFT)
                }),
            ),
            (
                Place::LocalReview,
                taken(true, consumes(|| Box::new(ReviewPane::new()))),
            ),
            (
                Place::Proposals,
                taken(true, |key| {
                    ProposalsPane::new(false).key(key) == KeyOutcome::Consumed
                        || matches!(command(key), Some(Command::Down | Command::Up))
                }),
            ),
        ];

        for (place, taken) in cases {
            let listed: BTreeSet<String> = PANES
                .iter()
                .filter(|(at, _, _)| *at == place)
                .flat_map(|(_, _, rows)| rows.iter())
                .flat_map(|row| row.keys.iter().map(|key| (*key).to_owned()))
                .collect();

            assert_eq!(listed, taken, "{place:?}");
        }
    }

    #[test]
    fn the_sheet_is_the_one_the_docs_page_is_built_from() {
        let sheet: Vec<_> = groups(Place::Window, Some("ctrl-space"))
            .into_iter()
            .map(|group| {
                let rows: Vec<_> = group
                    .rows
                    .into_iter()
                    .map(|row| serde_json::json!([row.keys, row.does]))
                    .collect();
                serde_json::json!({ "title": group.title, "rows": rows })
            })
            .collect();
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/gui-keys.json"))
                .expect("the fixture is JSON");

        assert_eq!(serde_json::Value::Array(sheet), fixture);
    }

    #[test]
    fn the_place_with_the_keyboard_leads_and_the_rest_keep_their_order() {
        let titles = |here| {
            groups(here, None)
                .into_iter()
                .map(|group| group.title)
                .collect::<Vec<_>>()
        };
        let from_window = titles(Place::Window);
        let from_diff = titles(Place::Diff);

        assert_eq!(from_window.len(), 28);
        assert_eq!(from_diff[..3], ["Diff", "Screens", "Panes and tabs"]);
        assert_eq!(from_diff.len(), 28);
    }

    #[test]
    fn configured_keys_make_a_group_only_when_there_are_some() {
        let bound = [("T".to_owned(), "Triage".to_owned())];
        let rows = configured(&bound, &[], &[], None)
            .into_iter()
            .flat_map(|group| group.rows)
            .map(|row| (row.keys, row.does))
            .collect::<Vec<_>>();

        assert_eq!(rows, [("T".to_owned(), "Triage".to_owned())]);
        assert!(configured(&[], &[], &[], None).is_empty());
        assert_eq!(
            configured(&[], &[], &bound, None)
                .first()
                .map(|group| group.place),
            Some(Place::Chords)
        );
        assert_eq!(
            configured(&[], &[], &[], Some("bad yaml"))
                .first()
                .map(|group| group.title),
            Some("Bindings · not read")
        );
    }

    #[test]
    fn rows_read_as_the_keymap_names_them() {
        let rows = |place, leader| {
            groups(place, leader)
                .into_iter()
                .next()
                .map_or_default(|group| group.rows)
        };
        let has = |rows: &[Binding], keys: &str, does: &str| {
            rows.iter().any(|row| row.keys == keys && row.does == does)
        };

        assert!(has(&rows(Place::List, None), "j", "Move down"));
        assert!(has(
            &rows(Place::List, None),
            "h",
            "Back through the tabs visited"
        ));
        assert!(has(
            &rows(Place::List, None),
            "l",
            "Forward through the tabs visited"
        ));
        assert!(has(&rows(Place::Top, None), "1-9", "Press a button"));
        assert!(has(
            &rows(Place::Diff, None),
            "Ctrl-D pagedown",
            "Page down"
        ));
        assert!(has(
            &rows(Place::Window, Some("ctrl-space")),
            "Ctrl-Space",
            "Prefix for top button keys"
        ));
    }
}
