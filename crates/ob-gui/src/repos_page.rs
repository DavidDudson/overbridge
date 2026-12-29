//! A repo page's read-only checkout of the default branch, and the apps run from it.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

use gpui::{Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, div, px};
use ob_gui_api::control_ids::{REPOS_APP_LOG, REPOS_APP_OPEN, REPOS_EDIT, REPOS_NEW_WORKSPACE};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};
use ob_proto::gui::RepoCheckout;

use crate::apps_menu;
use crate::controls::button::Button;
use crate::fonts::Typeset as _;
use crate::repos_view::{FixPress, OnIntent, ink};
use crate::running::Entry;
use crate::status_bar;

pub(crate) const NOTHING_TO_RUN: &str = "Nothing to run here";

/// What a press on the Repos screen asks of the shell.
pub(crate) enum Intent {
    Pick(Option<String>),
    Toggle(Box<apps_menu::Row>),
    Edit {
        editor: String,
        dir: PathBuf,
    },
    NewWorkspace(String),
    Fix(FixPress),
    /// Opens or closes a workflow of the default branch's graph.
    Fold {
        scope: String,
        workflow: String,
        open: bool,
    },
}

pub(crate) struct Main<'a> {
    pub(crate) repo: &'a str,
    pub(crate) checkout: Option<&'a RepoCheckout>,
    pub(crate) apps: &'a [Entry],
    pub(crate) problems: &'a [(String, String)],
}

fn checked_words(checkout: Option<&RepoCheckout>, now: u64) -> String {
    checkout
        .and_then(|checkout| Some((checkout.checked_at?, checkout.note.is_some())))
        .map_or_else(
            || "Getting the latest main\u{2026}".to_owned(),
            |(at, left_behind)| {
                let what = if left_behind {
                    "Checked"
                } else {
                    "Latest main, checked"
                };

                format!("{what} {}", status_bar::since(at, now))
            },
        )
}

/// The folder is there to open and to run apps from.
const fn there(checkout: &RepoCheckout) -> bool {
    checkout.checked_at.is_some() && !checkout.dir.is_empty()
}

fn editor_name(command: &str) -> &str {
    match command {
        "code" => "VS Code",
        "zed" => "Zed",
        "webstorm" => "WebStorm",
        other => other,
    }
}

/// Such as `running \u{b7} port 4200 \u{b7} up 3m`.
fn app_words(entry: &Entry, now: u64) -> String {
    let up = entry.started_at_ms.filter(|_| entry.app.on).map(|at| {
        format!(
            "up {}",
            status_bar::spelled(Duration::from_millis(now.saturating_sub(at)))
        )
    });

    [
        Some(entry.app.state.to_owned()),
        entry.app.port.map(|port| format!("port {port}")),
        up,
        entry.problem.map(str::to_owned),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

/// Starts the editor on the folder, reaped off the window's thread.
pub(crate) fn edit(editor: &str, dir: &PathBuf) -> Result<(), String> {
    let start = |command: &str| {
        Command::new(command)
            .arg(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    let mut child = start(editor)
        // some distributions install Zed as `zeditor`
        .or_else(|error| match (editor, error.kind()) {
            ("zed", std::io::ErrorKind::NotFound) => start("zeditor"),
            _ => Err(error),
        })
        .map_err(|error| format!("could not start {editor}: {error}"))?;
    std::thread::spawn(move || child.wait());

    Ok(())
}

fn row() -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S8)))
}

fn button(selector: String, label: impl Into<SharedString>, theme: &Theme) -> (Div, Button) {
    let id = SharedString::from(selector.clone());

    (
        div().flex_none().debug_selector(move || selector),
        Button::new(id, label, theme),
    )
}

fn actions(main: &Main<'_>, theme: &Theme, on_intent: &OnIntent) -> Div {
    let open = main.checkout.and_then(|checkout| {
        let editor = checkout.editor.clone()?;
        there(checkout).then_some(())?;
        let dir = PathBuf::from(&checkout.dir);
        let on_intent = Rc::clone(on_intent);
        let (slot, press) = button(
            format!("repos-edit-{}", main.repo),
            format!("Open in {}", editor_name(&editor)),
            theme,
        );

        Some(slot.child(press.on_press(REPOS_EDIT, move |_, window, cx| {
            let intent = Intent::Edit {
                editor: editor.clone(),
                dir: dir.clone(),
            };
            on_intent(intent, window, cx);
        })))
    });
    let repo = main.repo.to_owned();
    let on_intent = Rc::clone(on_intent);
    let (slot, press) = button(
        format!("repos-new-{}", main.repo),
        "New workspace from main",
        theme,
    );

    row().children(open).child(slot.child(press.on_press(
        REPOS_NEW_WORKSPACE,
        move |_, window, cx| {
            on_intent(Intent::NewWorkspace(repo.clone()), window, cx);
        },
    )))
}

fn app_row(entry: &Entry, now: u64, theme: &Theme, on_intent: &OnIntent) -> Div {
    let app = &entry.app;
    let (_, repo, id) = app.key();
    let selector = |what: &str| format!("repos-app-{what}-{repo}-{id}");
    let toggle = {
        let (row, on_intent) = (app.clone(), Rc::clone(on_intent));
        let (slot, press) = button(selector("toggle"), app.toggle.label(), theme);

        slot.child(press.disabled(app.blocked).on_press(
            app.toggle.control(),
            move |_, window, cx| {
                on_intent(Intent::Toggle(Box::new(row.clone())), window, cx);
            },
        ))
    };
    let open = app.url.clone().filter(|_| app.on).map(|url| {
        let (slot, press) = button(selector("open"), "Open", theme);

        slot.child(press.on_press(REPOS_APP_OPEN, move |_, _, cx| cx.open_url(&url)))
    });
    let log = {
        let path = app.log.clone();
        let (slot, press) = button(selector("log"), "Logs", theme);

        slot.child(press.on_press(REPOS_APP_LOG, move |_, _, cx| cx.open_with_system(&path)))
    };

    row()
        .child(ink(Token::InkBright, app.label.clone(), theme).typeset(text::LABEL_STRONG))
        .child(ink(Token::InkMuted, app_words(entry, now), theme))
        .child(toggle)
        .children(open)
        .child(log)
}

pub(crate) fn section(main: &Main<'_>, now: u64, theme: &Theme, on_intent: &OnIntent) -> Div {
    let muted = |words: &str| ink(Token::InkMuted, words.to_owned(), theme);
    let note = main
        .checkout
        .and_then(|checkout| checkout.note.clone())
        .map(|note| ink(Token::Ink, note, theme));
    let problems = main
        .problems
        .iter()
        .filter(|(repo, _)| repo == main.repo)
        .map(|(_, why)| ink(Token::Ink, why.clone(), theme));
    // nothing is known to run until the checkout is there
    let nothing =
        (main.checkout.is_some_and(there) && main.apps.is_empty()).then(|| muted(NOTHING_TO_RUN));

    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .child(ink(Token::Ink, checked_words(main.checkout, now), theme))
        .child(muted(
            "Read-only. It checks every minute while this page is open.",
        ))
        .children(note)
        .child(actions(main, theme, on_intent))
        .child(ink(Token::InkBright, "Run main", theme).typeset(text::LABEL_STRONG))
        .child(muted("Its own ports, so it runs beside your workspaces."))
        .children(
            main.apps
                .iter()
                .map(|entry| app_row(entry, now, theme, on_intent)),
        )
        .children(problems)
        .children(nothing)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::running::Running;

    const APPS: &str = include_str!("../../../proto/fixtures/gui/gui-apps.full.json");

    const CHECKOUT: &str = include_str!("../../../proto/fixtures/gui/gui-checkout.full.json");

    #[test]
    fn a_page_lists_only_its_repos_checkout_apps() {
        let mut running = Running::default();
        running.apply(&Ok(APPS.to_owned()));
        let listed = |repo| {
            let apps = running.of_checkout(repo);
            apps.iter()
                .map(|entry| {
                    let (workspace, repo, _) = entry.app.key();
                    (workspace.to_owned(), repo.to_owned())
                })
                .collect::<Vec<_>>()
        };

        assert_eq!(listed("web"), [("@explore".to_owned(), "web".to_owned())]);
        assert_eq!(listed("api"), []);
    }

    #[test]
    fn a_page_says_when_the_checkout_was_last_synced() {
        let synced: RepoCheckout = serde_json::from_str(CHECKOUT).expect("fixture");
        let first = RepoCheckout {
            checked_at: None,
            ..synced.clone()
        };
        let at = synced.checked_at.expect("synced");
        let moved = RepoCheckout {
            note: None,
            ..synced.clone()
        };

        assert_eq!(
            [
                checked_words(Some(&moved), at + 180_000),
                checked_words(Some(&synced), at + 180_000),
                checked_words(Some(&first), at),
            ],
            [
                "Latest main, checked 3m ago",
                "Checked 3m ago",
                "Getting the latest main\u{2026}",
            ]
        );
    }
}
