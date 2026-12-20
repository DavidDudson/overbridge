//! The panel's buttons in display order, their keys, and the URL and optimistic rules they share.

use ob_termtext::Color;

use crate::look::{
    BROOM, CLIPBOARD, DIFF, DONE, EDIT, MERGED, OFF, OK, PENDING, ALERT, TERMINAL, item_label,
    reviewer_label, reviewer_look, status_look,
};
use crate::model::{AppStatus, Custom, Ide, Link, Pr, PrTarget, Side, Snapshot, Status};

/// The panes a button toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Terminal,
    Diff,
}

impl Pane {
    /// The pane's name as the mux knows it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Diff => "diff",
        }
    }
}

/// What pressing a button does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Link(String),
    Editor { cmd: Vec<String>, dir: String },
    /// The app at this index of the snapshot.
    App(usize),
    Pane(Pane),
    Ready(PrTarget),
    Merge(PrTarget),
    Cleanup,
    Back,
    /// The configured button at this index of the snapshot.
    Custom(usize),
}

impl Action {
    /// The action's kind, as the panel's tests and logs name it.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Link(_) => "link",
            Self::Editor { .. } => "editor",
            Self::App(_) => "app",
            Self::Pane(_) => "pane",
            Self::Ready(_) => "ready",
            Self::Merge(_) => "merge",
            Self::Cleanup => "cleanup",
            Self::Back => "back",
            Self::Custom(_) => "custom",
        }
    }
}

/// A button of the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    pub label: String,
    pub action: Action,
    /// The key that presses it while the panel is focused; shown in the button.
    pub key: Option<char>,
    pub color: Option<Color>,
    pub side: Side,
    /// The PR row the button belongs to: the PR first, its actions at the right.
    pub pr_row: Option<usize>,
    /// The work item level it links to, 0 at the top.
    pub item_row: Option<usize>,
}

impl Button {
    const fn new(label: String, action: Action, side: Side) -> Self {
        Self {
            label,
            action,
            key: None,
            color: None,
            side,
            pr_row: None,
            item_row: None,
        }
    }
}

/// A Ready, Draft or Merge press the panel shows at once, before the refetch confirms it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrChange {
    Ready { pr: PrTarget, ready: bool },
    Merge { pr: PrTarget },
}

/// `snap` as it should look right after `change`: the PR (or every PR of its stack) flipped to draft or ready, or merged.
#[must_use]
pub fn apply_optimistic(snap: &Snapshot, change: &PrChange) -> Snapshot {
    let target = match change {
        PrChange::Ready { pr, .. } | PrChange::Merge { pr } => pr,
    };
    let numbers = if target.stack.is_empty() {
        vec![target.number]
    } else {
        target.stack.clone()
    };
    let mut next = snap.clone();

    for link in &mut next.links {
        let Some(pr) = link.pr.as_mut() else { continue };

        if pr.repo != target.repo || !numbers.contains(&pr.number) {
            continue;
        }

        match change {
            PrChange::Ready { ready, .. } => pr.draft = !ready,
            PrChange::Merge { .. } => link.status = Some(Status::Merged),
        }
    }

    next
}

const PR_KEYS: [char; 4] = ['p', 'u', 'w', 'c'];

/// The keys links take: `i` for the claimed work item, then `p` `u` `w` `c` for PRs and `i` for a plain link.
struct LinkKeys {
    prs: std::slice::Iter<'static, char>,
    issue: Option<char>,
    claimed: Option<usize>,
}

impl LinkKeys {
    fn new(snap: &Snapshot) -> Self {
        Self {
            prs: PR_KEYS.iter(),
            issue: Some('i'),
            claimed: snap.links.iter().rposition(|link| link.item.is_some()),
        }
    }

    fn next(&mut self, link: &Link, index: usize) -> Option<char> {
        if link.item.is_some() {
            return if self.claimed == Some(index) {
                self.issue.take()
            } else {
                None
            };
        }

        if link.status.is_some() || link.label.contains('#') {
            self.prs.next().copied()
        } else {
            self.issue.take()
        }
    }
}

/// The text of a link button: a PR's repo, number, layer and title, a work item's label, or the link's own.
fn link_name(link: &Link) -> String {
    let Some(pr) = &link.pr else {
        return link
            .item
            .as_ref()
            .map_or_else(|| link.label.clone(), item_label);
    };
    let layer = pr
        .layer
        .map_or_else(String::new, |at| format!(" {}/{}", at.index, at.of));
    let title = if pr.title.is_empty() {
        String::new()
    } else {
        format!(" {}", pr.title)
    };

    format!("{} #{}{layer}{title}", pr.repo, pr.number)
}

/// A PR's reviewers, then its Ready/Draft and Merge actions, on the PR's own row.
fn pr_buttons(link: &Link, pr: &Pr, row: usize) -> Vec<Button> {
    let mut out: Vec<Button> = pr
        .reviewers
        .iter()
        .map(|reviewer| Button {
            color: Some(reviewer_look(reviewer.state).1),
            pr_row: Some(row),
            ..Button::new(
                reviewer_label(reviewer),
                Action::Link(reviewer.url.clone().unwrap_or_else(|| link.url.clone())),
                Side::Right,
            )
        })
        .collect();
    let open = !matches!(link.status, Some(Status::Merged | Status::Closed));

    if !open || pr.claimed == Some(false) {
        return out;
    }

    let label = if pr.draft {
        format!("{DONE} Ready")
    } else {
        format!("{EDIT} Draft")
    };
    out.push(Button {
        pr_row: Some(row),
        ..Button::new(label, Action::Ready(pr.target()), Side::Right)
    });

    if link.status == Some(Status::Mergeable) && !pr.draft {
        let label = if pr.stack.len() > 1 {
            format!("{MERGED} Merge stack")
        } else {
            format!("{MERGED} Merge")
        };
        out.push(Button {
            color: Some(Color::Purple),
            pr_row: Some(row),
            ..Button::new(label, Action::Merge(pr.target()), Side::Right)
        });
    }

    out
}

/// A button per link: each level of the work item hierarchy and each PR, the PR followed by its reviewers and actions.
fn link_buttons(snap: &Snapshot) -> Vec<Button> {
    let mut keys = LinkKeys::new(snap);
    let mut out = Vec::new();
    let mut pr_row = 0_usize;
    let mut item_row = 0_usize;

    for (index, link) in snap.links.iter().enumerate() {
        let (icon, color) = link
            .status
            .map_or((CLIPBOARD, None), |status| {
                let (mark, hue) = status_look(status);

                (mark, Some(hue))
            });
        let item_at = link.item.as_ref().map(|_| {
            let at = item_row;
            item_row = item_row.saturating_add(1);

            at
        });
        out.push(Button {
            key: keys.next(link, index),
            color,
            pr_row: link.pr.as_ref().map(|_| pr_row),
            item_row: item_at,
            ..Button::new(
                format!("{icon} {}", link_name(link)),
                Action::Link(link.url.clone()),
                Side::Left,
            )
        });

        if let Some(pr) = &link.pr {
            out.extend(pr_buttons(link, pr, pr_row));
            pr_row = pr_row.saturating_add(1);
        }
    }

    out
}

/// The configured buttons, named by repo when the workspace holds several.
fn custom_buttons(snap: &Snapshot) -> Vec<Button> {
    let mut repos: Vec<&str> = snap.custom.iter().map(|item| item.repo.as_str()).collect();
    repos.sort_unstable();
    repos.dedup();

    snap.custom
        .iter()
        .enumerate()
        .map(|(at, custom)| custom_button(custom, at, repos.len() > 1))
        .collect()
}

fn custom_button(custom: &Custom, at: usize, named: bool) -> Button {
    let name = if named {
        format!("{} {}", custom.repo, custom.label)
    } else {
        custom.label.clone()
    };
    let label = match custom.text.as_deref() {
        Some(text) if !text.is_empty() => format!("{name}: {text}"),
        Some(_) | None => name,
    };

    Button {
        color: custom.color.as_deref().and_then(Color::from_name),
        ..Button::new(label, Action::Custom(at), custom.side)
    }
}

fn app_buttons(snap: &Snapshot) -> Vec<Button> {
    snap.apps
        .iter()
        .enumerate()
        .filter(|(_, app)| app.available)
        .map(|(at, app)| {
            let (mark, color) = match app.status {
                AppStatus::Stopped => (OFF, None),
                AppStatus::Starting => (PENDING, Some(Color::Yellow)),
                AppStatus::Running => (OK, Some(Color::Green)),
                AppStatus::Exited => (ALERT, Some(Color::Red)),
            };
            let port = match (app.status, app.port) {
                (AppStatus::Stopped, _) | (_, None) => String::new(),
                (_, Some(number)) => format!(" :{number}"),
            };

            Button {
                color,
                ..Button::new(
                    format!("{mark} {}{port}", app.label),
                    Action::App(at),
                    Side::Right,
                )
            }
        })
        .collect()
}

const fn ide_command(ide: Ide) -> (&'static str, &'static str) {
    match ide {
        Ide::Vscode => ("vscode", "code"),
        Ide::Zed => ("zed", "zed"),
        Ide::Webstorm => ("webstorm", "webstorm"),
    }
}

fn ide_named(name: &str) -> Option<Ide> {
    [Ide::Vscode, Ide::Zed, Ide::Webstorm]
        .into_iter()
        .find(|ide| ide_command(*ide).0 == name)
}

/// Split an editor env value like `code -w` (or an ide name like `zed`) into a label and a command.
fn editor_from_env(editor: &str) -> Option<(String, Vec<String>)> {
    let words: Vec<String> = editor.split_whitespace().map(str::to_owned).collect();

    match words.as_slice() {
        [] => None,
        [only] if only == "none" => None,
        [only] => Some(ide_named(only).map_or_else(
            || (base_name(only), words.clone()),
            |ide| (only.clone(), vec![ide_command(ide).1.to_owned()]),
        )),
        [first, ..] => Some((base_name(first), words.clone())),
    }
}

fn base_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

/// The editor button, then a toggle per pane.
fn launcher_buttons(snap: &Snapshot) -> Vec<Button> {
    let mut out = Vec::new();
    let editor = snap.ide.map_or_else(
        || snap.editor.as_deref().and_then(editor_from_env),
        |ide| {
            let (name, command) = ide_command(ide);

            Some((name.to_owned(), vec![command.to_owned()]))
        },
    );

    if let Some((label, cmd)) = editor {
        out.push(Button::new(
            format!("{EDIT} {label}"),
            Action::Editor {
                cmd,
                dir: snap.dir.clone(),
            },
            Side::Right,
        ));
    }

    for (pane, label) in [
        (Pane::Terminal, format!("{TERMINAL} terminal")),
        (Pane::Diff, format!("{DIFF} diff")),
    ] {
        let shown = snap
            .panes
            .as_ref()
            .is_none_or(|names| names.iter().any(|name| name == pane.name()));

        if shown {
            out.push(Button::new(label, Action::Pane(pane), Side::Right));
        }
    }

    out
}

/// The key of a button that has none yet: `y` ready/draft and `m` merge on the first PR's row, `1` to `9` the apps,
/// `e` the editor, `t` `D` the panes, `C` Cleanup, `b` back. Links keep the key they were given.
fn key_of(button: &Button, apps: &mut usize) -> Option<char> {
    let first_row = button.pr_row == Some(0);

    match &button.action {
        Action::Link(_) | Action::Custom(_) => button.key,
        Action::Ready(_) => first_row.then_some('y'),
        Action::Merge(_) => first_row.then_some('m'),
        Action::App(_) if *apps < 9 => {
            *apps = apps.saturating_add(1);

            u32::try_from(*apps)
                .ok()
                .and_then(|digit| char::from_digit(digit, 10))
        }
        Action::App(_) => None,
        Action::Editor { .. } => Some('e'),
        Action::Pane(Pane::Terminal) => Some('t'),
        Action::Pane(Pane::Diff) => Some('D'),
        Action::Back => Some('b'),
        Action::Cleanup => Some('C'),
    }
}

/// Buttons in display order. Left: work item and PR links, then Cleanup when the workspace can be wiped.
/// Right: apps, the editor, then the terminal and diff toggles. Apps ruled out by `when:` are left out.
#[must_use]
pub fn buttons(snap: &Snapshot) -> Vec<Button> {
    let mut out = Vec::new();

    if let Some(back) = &snap.back {
        out.push(Button::new(format!("⇄ {back}"), Action::Back, Side::Left));
    }

    out.extend(link_buttons(snap));

    if snap.cleanup {
        out.push(Button::new(
            format!("{BROOM} Cleanup"),
            Action::Cleanup,
            Side::Left,
        ));
    }

    out.extend(custom_buttons(snap));
    out.extend(app_buttons(snap));
    out.extend(launcher_buttons(snap));

    let mut apps = 0_usize;

    out.into_iter()
        .map(|button| Button {
            key: key_of(&button, &mut apps),
            ..button
        })
        .collect()
}

/// `encodeURIComponent`: everything but letters, digits and `-_.!~*'()` is percent-encoded as UTF-8.
fn encode_component(text: &str) -> String {
    let mut out = String::new();

    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.extend(
                [byte >> 4, byte & 0x0f]
                    .into_iter()
                    .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
                    .map(|digit| digit.to_ascii_uppercase()),
            );
        }
    }

    out
}

/// Fill `{ws}`, `{repo}`, `{branch}`, `{pr}` and `{item}` in a button's URL from its env, each URL-encoded.
#[must_use]
pub fn button_url(template: &str, env: &std::collections::BTreeMap<String, String>) -> String {
    let mut out = template.to_owned();

    for (name, var) in [
        ("ws", "OVERBRIDGE_NAME"),
        ("repo", "OVERBRIDGE_REPO"),
        ("branch", "OVERBRIDGE_BRANCH"),
        ("pr", "OVERBRIDGE_PR"),
        ("item", "OVERBRIDGE_ITEM"),
    ] {
        let value = env.get(var).map_or("", String::as_str);
        out = out.replace(&format!("{{{name}}}"), &encode_component(value));
    }

    out
}
