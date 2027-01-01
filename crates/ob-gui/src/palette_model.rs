//! Actions come from the table the shortcuts sheet reads (`key_groups`), and choosing one presses its key, so the window has
//! one way to do each thing.

use std::collections::BTreeMap;

use gpui::{Keystroke, Modifiers};
use ob_gui_api::{Command, Target};

use crate::actions::DOWN;
use crate::controller::{MORE_COMMAND, OPEN_PALETTE, TOGGLE_SIDEBAR_COMMAND};
use crate::key_groups::{self, ANSWER, Binding, Place};
use crate::more_menu::{More, Row as MoreRow};
use crate::overlays::command_palette::{Entry, Group};
use crate::pr_header::HeaderAction;
use crate::screens::{self, SCREENS, key_label};
use crate::shell::SHORTCUTS;
use crate::status_bar::Server;
use crate::tabs;

const NUMBERED: &str = "alt-1";
pub(crate) const NO_WORKSPACE: &str = "no workspace is open";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Choice {
    NewWorkspace,
    NewAdminWorkspace,
    Screensaver,
    Findings,
    CiPanel,
    Requests,
    Proposals,
    /// A key of the window or of the pane that has the keyboard.
    Key(String),
    /// A workspace list key, wherever the keyboard is.
    List(String),
    Command(Target),
    Workspace(String),
    PauseArmada {
        name: String,
        pause: bool,
    },
    Header(HeaderAction),
    More(More),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HeaderEntry {
    pub(crate) action: HeaderAction,
    pub(crate) reason: Option<&'static str>,
}

/// Startup state that a chord needs.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Setup {
    pub(crate) chat: bool,
    pub(crate) editor: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cursor {
    Nowhere,
    Card,
    Fold,
}

/// Only what decides which entries can run.
#[derive(Debug, Clone, Copy)]
pub(crate) struct State<'a> {
    pub(crate) here: Place,
    pub(crate) leader: Option<&'a str>,
    /// In list order, with whether each is iceboxed.
    pub(crate) workspaces: &'a [(&'a str, bool)],
    /// The armadas that can be paused or resumed, with whether choosing one pauses it.
    pub(crate) armadas: &'a [(&'a str, bool)],
    pub(crate) focused: bool,
    pub(crate) cursor: Cursor,
    /// A field takes what is typed.
    pub(crate) typing: bool,
    /// Open tabs, and waiting workspaces that are not iceboxed.
    pub(crate) tabs: usize,
    pub(crate) waiting: usize,
    /// The leader chord does not reach through what covers the pane.
    pub(crate) covered: bool,
    pub(crate) server: Server,
    pub(crate) setup: Setup,
    /// Window commands, then the focused workspace's top buttons.
    pub(crate) commands: &'a [Command],
    pub(crate) buttons: &'a [Command],
    pub(crate) header: &'a [HeaderEntry],
    pub(crate) more: &'a [MoreRow],
}

#[derive(Debug)]
pub(crate) struct Model {
    pub(crate) groups: Vec<Group>,
    pub(crate) choices: BTreeMap<String, Choice>,
}

#[derive(Default)]
struct Builder {
    actions: Vec<Entry>,
    goto: Vec<Entry>,
    choices: BTreeMap<String, Choice>,
}

fn entry(id: &str, label: &str, key: Option<String>, reason: Option<String>) -> Entry {
    let mut entry = Entry::new(id.to_owned(), label.to_owned());
    entry.key = key.map(Into::into);
    entry.reason = reason.map(Into::into);
    entry
}

/// None when it can run.
fn blocked(key: &str, state: &State<'_>) -> Option<&'static str> {
    let (met, why) = match key {
        "alt-i" if !state.setup.chat => (false, "chat is off (gui-chat.enabled)"),
        "alt-e" if !state.setup.editor => (false, "OB_GUI_EDIT is not set"),
        "alt-t" | "alt-n" | "alt-s" | "alt-d" | "alt-shift-d" | "alt-a" | "alt-z" | "alt-x"
        | "ctrl-alt-c" | "alt-i" | "alt-e" | "alt-o" => (state.focused, NO_WORKSPACE),
        NUMBERED => (false, "no workspaces"),
        "alt-." | "alt-," => (
            state.workspaces.iter().any(|(_, iceboxed)| !iceboxed),
            "no workspaces",
        ),
        "alt-]" | "alt-[" => (state.tabs > 0, "no tab is open"),
        "alt-w" => (state.waiting > 0, "no workspace is waiting"),
        MORE_COMMAND if state.covered => (false, "an overlay covers the pane"),
        MORE_COMMAND => (state.focused, NO_WORKSPACE),
        leader if state.leader == Some(leader) && state.covered => {
            (false, "an overlay covers the pane")
        }
        leader if state.leader == Some(leader) => (state.focused, NO_WORKSPACE),
        _ => (true, ""),
    };

    (!met).then_some(why)
}

impl Builder {
    fn window_row(&mut self, row: &Binding, state: &State<'_>) {
        let screen = screens::keyed().any(|screen| screen.key == row.key);
        let numbered = row.key == NUMBERED && !state.workspaces.is_empty();
        if row.key == OPEN_PALETTE || row.key == ANSWER || screen || numbered {
            return;
        }
        let id = format!("key:{}", row.key);
        let choice = if row.key == "?" {
            Choice::Command(Target::Button(SHORTCUTS.to_owned()))
        } else if row.key == TOGGLE_SIDEBAR_COMMAND || row.key == MORE_COMMAND {
            Choice::Command(Target::Button(row.key.clone()))
        } else {
            Choice::Key(row.key.clone())
        };
        let reason = blocked(&row.key, state).map(str::to_owned);
        self.actions
            .push(entry(&id, &row.does, Some(row.keys.clone()), reason));
        self.choices.insert(id, choice);
    }

    fn sidebar_without_chord(&mut self) {
        let id = format!("key:{TOGGLE_SIDEBAR_COMMAND}");
        let choice = Choice::Command(Target::Button(TOGGLE_SIDEBAR_COMMAND.to_owned()));
        self.actions
            .push(entry(&id, "Collapse or expand the sidebar", None, None));
        self.choices.insert(id, choice);
    }

    fn list_row(&mut self, row: &Binding, state: &State<'_>) {
        let id = format!("list:{}", row.key);
        let (runs, why) = match row.key.as_str() {
            "enter" | "c" => (state.cursor != Cursor::Nowhere, "no row is selected"),
            "d" | "z" => (state.cursor == Cursor::Card, "no row is selected"),
            " " => (state.cursor == Cursor::Fold, "no folded block is selected"),
            _ => (true, ""),
        };
        let reason = (!runs).then(|| why.to_owned());
        let mut listed = entry(&id, &row.does, Some(row.keys.clone()), reason);
        listed.lead = Some("List".into());
        self.actions.push(listed);
        self.choices.insert(id, Choice::List(row.key.clone()));
    }

    fn pane_row(&mut self, group: Place, title: &str, row: &Binding, state: &State<'_>) {
        let id = format!("pane:{title}:{}", row.key);
        // A field would take a key that types; the composer's own rows are what it reads.
        let typed = state.typing && group != Place::Composer && row.key.chars().count() == 1;
        let reason = if group == state.here {
            typed.then(|| "a text field has focus".to_owned())
        } else {
            Some(format!("only in {title}"))
        };
        let mut listed = entry(&id, &row.does, Some(row.keys.clone()), reason);
        listed.lead = Some(title.to_owned().into());
        self.actions.push(listed);
        self.choices.insert(id, Choice::Key(row.key.clone()));
    }

    fn go_to(&mut self, id: String, label: &str, key: Option<String>, choice: Choice) {
        self.goto.push(entry(&id, label, key, None));
        self.choices.insert(id, choice);
    }

    fn workspaces(&mut self, state: &State<'_>) {
        let open = state.workspaces.iter().filter(|(_, iceboxed)| !iceboxed);
        for (number, (ws, _)) in (1_usize..).zip(open) {
            let key = (number <= 9).then(|| key_label(&format!("alt-{number}")));
            let id = format!("ws:{ws}");
            self.go_to(id, ws, key, Choice::Workspace((*ws).to_owned()));
        }
    }

    /// Screens with no tab, then each orchestration tab under its screen's key.
    fn screens(&mut self) {
        for screen in SCREENS.iter().filter(|screen| screen.tab.is_none()) {
            let id = format!("key:{}", screen.key);
            let choice = Choice::Key(screen.key.to_owned());
            self.go_to(id, screen.label, Some(key_label(screen.key)), choice);
        }
        for command in tabs::commands() {
            let Target::Tab(name) = &command.target else {
                continue;
            };
            let screen = match tabs::Tab::from_name(name) {
                Some(tab) => SCREENS.iter().find(|screen| screen.tab == Some(tab)),
                None => (name == screens::CHECKS_NAME).then_some(&screens::CHECKS),
            };
            let id = screen.map_or_else(
                || format!("tab:{name}"),
                |screen| format!("key:{}", screen.key),
            );
            let key = screen.map(|screen| key_label(screen.key));
            self.go_to(id, &command.title, key, Choice::Command(command.target));
        }
    }

    fn findings(&mut self, focused: bool) {
        let reason = (!focused).then(|| NO_WORKSPACE.to_owned());
        let id = "findings".to_owned();
        self.actions
            .push(entry(&id, "Open the findings panel", None, reason));
        self.choices.insert(id, Choice::Findings);
    }

    fn ci_panel(&mut self, focused: bool) {
        let id = "ci-panel".to_owned();
        let reason = (!focused).then(|| NO_WORKSPACE.to_owned());
        self.actions.push(entry(&id, "Show CI panel", None, reason));
        self.choices.insert(id, Choice::CiPanel);
    }

    fn requests(&mut self) {
        let id = "requests-pane".to_owned();
        self.actions.push(entry(&id, "Show requests", None, None));
        self.choices.insert(id, Choice::Requests);
    }

    fn proposals(&mut self) {
        let id = "proposals-pane".to_owned();
        self.actions.push(entry(&id, "Show proposals", None, None));
        self.choices.insert(id, Choice::Proposals);
    }

    fn screensaver(&mut self) {
        let id = "screensaver".to_owned();
        self.actions
            .push(entry(&id, "Start screensaver", None, None));
        self.choices.insert(id, Choice::Screensaver);
    }

    fn armadas(&mut self, armadas: &[(&str, bool)], server: Server) {
        let reason = (server == Server::Disconnected).then(|| DOWN.to_owned());
        for &(name, pause) in armadas {
            let id = format!("armada:{name}");
            let verb = if pause { "Pause" } else { "Resume" };
            let label = format!("{verb} armada {name}");
            self.actions.push(entry(&id, &label, None, reason.clone()));
            let name = name.to_owned();
            self.choices.insert(id, Choice::PauseArmada { name, pause });
        }
    }

    fn new_workspace(&mut self, server: Server) {
        let reason = (server == Server::Disconnected).then(|| DOWN.to_owned());
        let id = "new-workspace".to_owned();
        self.actions
            .push(entry(&id, "New workspace\u{2026}", None, reason));
        self.choices.insert(id, Choice::NewWorkspace);
        let reason = (server == Server::Disconnected).then(|| DOWN.to_owned());
        let id = "new-admin-workspace".to_owned();
        self.actions
            .push(entry(&id, "New admin workspace\u{2026}", None, reason));
        self.choices.insert(id, Choice::NewAdminWorkspace);
    }

    fn header(&mut self, header: &[HeaderEntry], leader: Option<&str>) {
        for entry_of in header {
            let action = entry_of.action;
            let key = leader
                .zip(action.leader_key())
                .map(|(leader, key)| format!("{} {key}", key_label(leader)));
            let reason = entry_of.reason.map(str::to_owned);
            let id = format!("key:{}", action.id());
            self.actions.push(entry(&id, action.title(), key, reason));
            self.choices.insert(id, Choice::Header(action));
        }
    }

    fn more(&mut self, rows: &[MoreRow], leader: Option<&str>, listed: &[Command]) {
        // the welcome is already listed as its tab
        for row in rows.iter().filter(|row| !matches!(row.what, More::Welcome)) {
            if let More::Button(button) = &row.what
                && listed
                    .iter()
                    .any(|command| matches!(&command.target, Target::Button(key) if key == button))
            {
                continue;
            }
            let key = leader
                .zip(row.what.leader_key())
                .map(|(leader, key)| format!("{} {key}", key_label(leader)));
            let id = if let More::Button(button) = &row.what {
                format!("command:{button}")
            } else {
                format!("key:{}", row.what.id())
            };
            self.actions
                .push(entry(&id, &row.label, key, row.reason.clone()));
            self.choices.insert(id, Choice::More(row.what.clone()));
        }
    }

    fn commands(&mut self, commands: &[Command], reason: Option<&str>) {
        for command in commands {
            let Target::Button(button) = &command.target else {
                continue;
            };
            let id = format!("command:{button}");
            let reason = reason.map(str::to_owned);
            self.actions.push(entry(&id, &command.title, None, reason));
            self.choices
                .insert(id, Choice::Command(command.target.clone()));
        }
    }
}

/// What can run comes first.
pub(crate) fn model(state: &State<'_>) -> Model {
    let mut builder = Builder::default();
    for group in key_groups::groups(state.here, state.leader) {
        for row in &group.rows {
            if row.header {
                continue;
            }
            if matches!(group.place, Place::Window | Place::Chords) {
                builder.window_row(row, state);
            } else if group.place == Place::List {
                builder.list_row(row, state);
            } else {
                builder.pane_row(group.place, group.title, row, state);
            }
        }
    }
    // with no leader there is no chord row to make the entry from
    if state.leader.is_none() {
        builder.sidebar_without_chord();
    }
    builder.new_workspace(state.server);
    builder.screensaver();
    builder.findings(state.focused);
    builder.ci_panel(state.focused);
    builder.requests();
    builder.proposals();
    builder.armadas(state.armadas, state.server);
    builder.header(state.header, state.leader);
    builder.more(state.more, state.leader, state.buttons);
    builder.commands(state.commands, None);
    let refused = if state.server == Server::Disconnected {
        Some(DOWN)
    } else {
        (!state.focused).then_some(NO_WORKSPACE)
    };
    builder.commands(state.buttons, refused);
    builder.workspaces(state);
    builder.screens();
    builder.actions.sort_by_key(|entry| entry.reason.is_some());

    let group = |title: &'static str, entries| Group {
        title: title.into(),
        entries,
    };
    Model {
        groups: vec![
            group("Actions", builder.actions),
            group("Navigation", builder.goto),
        ],
        choices: builder.choices,
    }
}

pub(crate) fn keystroke(key: &str) -> Option<Keystroke> {
    let mut letters = key.chars();
    if let (Some(letter), None) = (letters.next(), letters.next()) {
        let name = if letter == ' ' {
            "space".to_owned()
        } else {
            letter.to_ascii_lowercase().to_string()
        };

        return Some(Keystroke {
            modifiers: Modifiers {
                shift: letter.is_ascii_uppercase(),
                ..Modifiers::default()
            },
            key: name,
            key_char: Some(key.to_owned()),
        });
    }
    let mut modifiers = Modifiers::default();
    let mut name = key;
    loop {
        if let Some(rest) = name.strip_prefix("ctrl-") {
            modifiers.control = true;
            name = rest;
        } else if let Some(rest) = name.strip_prefix("alt-") {
            modifiers.alt = true;
            name = rest;
        } else if let Some(rest) = name.strip_prefix("shift-") {
            modifiers.shift = true;
            name = rest;
        } else {
            break;
        }
    }

    (!name.is_empty()).then(|| Keystroke {
        modifiers,
        key: name.to_owned(),
        key_char: None,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::LazyLock;

    use ob_gui_api::key_name;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::shell::key_of;

    const LEADER: &str = "ctrl-space";
    const HEADER: [HeaderEntry; 7] = [
        HeaderEntry {
            action: HeaderAction::Apps,
            reason: None,
        },
        HeaderEntry {
            action: HeaderAction::Merge,
            reason: None,
        },
        HeaderEntry {
            action: HeaderAction::Details,
            reason: None,
        },
        HeaderEntry {
            action: HeaderAction::CopyLink,
            reason: None,
        },
        HeaderEntry {
            action: HeaderAction::Open,
            reason: None,
        },
        HeaderEntry {
            action: HeaderAction::FailedLog,
            reason: None,
        },
        HeaderEntry {
            action: HeaderAction::Checks,
            reason: None,
        },
    ];

    static MORE: LazyLock<Vec<MoreRow>> = LazyLock::new(|| {
        More::KEYED
            .into_iter()
            .map(|what| MoreRow {
                label: what.title().to_owned(),
                what,
                reason: None,
                note: None,
            })
            .collect()
    });

    fn state<'a>(here: Place, workspaces: &'a [(&'a str, bool)]) -> State<'a> {
        State {
            here,
            leader: Some(LEADER),
            workspaces,
            armadas: &[],
            focused: false,
            cursor: Cursor::Nowhere,
            typing: false,
            tabs: 0,
            waiting: 0,
            covered: false,
            server: Server::Connected,
            setup: Setup::default(),
            commands: &[],
            buttons: &[],
            header: &HEADER,
            more: &MORE,
        }
    }

    fn found(model: &Model, id: &str) -> Entry {
        model
            .groups
            .iter()
            .flat_map(|group| &group.entries)
            .find(|entry| entry.id.as_ref() == id)
            .cloned()
            .expect(id)
    }

    #[test]
    fn a_configured_button_the_top_view_does_not_list_still_has_an_entry() {
        let rows = [MoreRow {
            what: More::Button("api/deploy".to_owned()),
            label: "Deploy".to_owned(),
            reason: None,
            note: None,
        }];

        let model = model(&State {
            more: &rows,
            ..state(Place::Window, &[])
        });

        assert_eq!(found(&model, "command:api/deploy").label.as_ref(), "Deploy");

        let listed = [Command {
            title: "Deploy".to_owned(),
            target: Target::Button("api/deploy".to_owned()),
        }];
        let once = super::model(&State {
            more: &rows,
            buttons: &listed,
            focused: true,
            ..state(Place::Window, &[])
        });
        let entries = once
            .groups
            .iter()
            .flat_map(|group| &group.entries)
            .filter(|entry| entry.id.as_ref() == "command:api/deploy")
            .count();

        assert_eq!(entries, 1);
    }

    #[test]
    fn the_more_menu_command_says_why_it_cannot_open() {
        for (focused, covered, reason) in [
            (true, false, None),
            (false, false, Some("no workspace is open")),
            (true, true, Some("an overlay covers the pane")),
        ] {
            let model = model(&State {
                focused,
                covered,
                ..state(Place::Window, &[])
            });

            let listed = found(&model, "key:window:more");

            assert_eq!(listed.reason.as_deref(), reason);
        }
    }

    #[test]
    fn the_sidebar_command_stays_listed_with_no_leader() {
        let model = model(&State {
            leader: None,
            ..state(Place::Window, &[])
        });

        assert_eq!(found(&model, "key:window:sidebar").key, None);
    }

    #[test]
    fn every_row_of_the_keyboard_help_has_an_entry_with_its_key() {
        let model = model(&state(Place::Diff, &[("a", false)]));
        let shown: BTreeSet<(String, String)> = model
            .groups
            .iter()
            .flat_map(|group| &group.entries)
            .filter_map(|entry| Some((entry.id.to_string(), entry.key.as_ref()?.to_string())))
            .collect();
        let id_of = |place, title, key: &str| {
            if matches!(place, Place::Window | Place::Chords) {
                format!("key:{key}")
            } else if place == Place::List {
                format!("list:{key}")
            } else {
                format!("pane:{title}:{key}")
            }
        };

        let missing: Vec<(String, String)> = key_groups::groups(Place::Diff, Some(LEADER))
            .into_iter()
            .flat_map(|group| {
                let (place, title) = (group.place, group.title);
                group
                    .rows
                    .into_iter()
                    .map(move |row| (id_of(place, title, &row.key), row))
            })
            // the palette's own chord has no entry, and the numbered one is an entry for each workspace
            .filter(|(_, row)| ![OPEN_PALETTE, NUMBERED, ANSWER].contains(&row.key.as_str()))
            .map(|(id, row)| (id, row.keys))
            .filter(|row| !shown.contains(row))
            .collect();

        assert_eq!(missing, Vec::<(String, String)>::new());
        assert!(
            !model.choices.contains_key("key:1"),
            "answers only on the thread"
        );
    }

    #[test]
    fn the_checks_entry_keeps_its_screen_key_and_opens_by_name() {
        let model = model(&state(Place::Window, &[]));

        assert_eq!(found(&model, "key:f7").key.as_deref(), Some("F7"));
        assert!(matches!(
            model.choices.get("key:f7"),
            Some(Choice::Command(Target::Tab(name))) if name == "@checks"
        ));
    }

    #[test]
    fn what_cannot_run_says_why() {
        let model = model(&state(Place::Diff, &[]));
        let reason = |id| found(&model, id).reason.map(|why| why.to_string());

        assert_eq!(reason("pane:Diff:s"), None);
        assert_eq!(reason("pane:Perf:S"), Some("only in Perf".to_owned()));
        assert_eq!(reason("key:alt-d"), Some("no workspace is open".to_owned()));
        assert_eq!(reason("list:d"), Some("no row is selected".to_owned()));
        assert_eq!(reason("list:j"), None);
        assert_eq!(
            [
                reason("key:alt-]"),
                reason("key:alt-w"),
                reason("key:alt-.")
            ],
            [
                Some("no tab is open".to_owned()),
                Some("no workspace is waiting".to_owned()),
                Some("no workspaces".to_owned()),
            ]
        );
    }

    #[test]
    fn each_armada_offers_to_pause_or_resume() {
        let armadas = [("night", true), ("day", false)];
        let model = model(&State {
            armadas: &armadas,
            ..state(Place::Window, &[])
        });

        assert_eq!(
            found(&model, "armada:night").label.as_ref(),
            "Pause armada night"
        );
        assert_eq!(
            found(&model, "armada:day").label.as_ref(),
            "Resume armada day"
        );
    }

    #[test]
    fn workspaces_are_numbered_past_the_iceboxed_ones() {
        let model = model(&state(
            Place::List,
            &[("a", false), ("b", true), ("c", false)],
        ));
        let key = |id| found(&model, id).key.map(|key| key.to_string());

        assert_eq!(
            [key("ws:a"), key("ws:c")],
            [Some("Alt-1".to_owned()), Some("Alt-2".to_owned())]
        );
        assert!(!model.choices.contains_key("ws:b"), "iceboxed");
    }

    #[test]
    fn the_cursor_and_a_field_decide_what_runs() {
        let folded = State {
            cursor: Cursor::Fold,
            typing: true,
            ..state(Place::Diff, &[("a", true)])
        };
        let model = model(&folded);
        let reason = |id| found(&model, id).reason.map(|why| why.to_string());

        assert_eq!(
            [
                reason("list:enter"),
                reason("list:d"),
                reason("pane:Diff:s")
            ],
            [
                None,
                Some("no row is selected".to_owned()),
                Some("a text field has focus".to_owned()),
            ]
        );
        assert_eq!(reason("key:alt-."), Some("no workspaces".to_owned()));
    }

    #[test]
    fn the_ci_panel_entry_needs_a_focused_workspace() {
        let reason = |focused| {
            let model = model(&State {
                focused,
                ..state(Place::Diff, &[("a", true)])
            });
            found(&model, "ci-panel").reason.map(|why| why.to_string())
        };

        assert_eq!(
            [reason(true), reason(false)],
            [None, Some(NO_WORKSPACE.to_owned())]
        );
    }

    #[test]
    fn a_replayed_key_reads_back_as_the_name_it_came_from() {
        let model = model(&state(Place::Diff, &[]));
        let wrong: Vec<&String> = model
            .choices
            .values()
            .filter_map(|choice| match choice {
                // chords with a modifier are matched on the keystroke, not on the keymap's name
                Choice::Key(key) if !key.contains('-') => Some(key),
                Choice::Key(_)
                | Choice::List(_)
                | Choice::Command(_)
                | Choice::Workspace(_)
                | Choice::Header(_)
                | Choice::More(_)
                | Choice::NewWorkspace
                | Choice::NewAdminWorkspace
                | Choice::Screensaver
                | Choice::Findings
                | Choice::CiPanel
                | Choice::Requests
                | Choice::Proposals
                | Choice::PauseArmada { .. } => None,
            })
            .filter(|key| {
                keystroke(key).map(|stroke| key_name(&key_of(&stroke))) != Some((*key).clone())
            })
            .collect();

        assert_eq!(wrong, Vec::<&String>::new());
    }

    #[test]
    fn a_chord_is_replayed_with_every_modifier_it_names() {
        let held = |name| {
            keystroke(name).map(|stroke| {
                let modifiers = stroke.modifiers;
                (
                    [modifiers.control, modifiers.alt, modifiers.shift],
                    stroke.key,
                )
            })
        };

        assert_eq!(
            [held("ctrl-alt-c"), held("shift-enter"), held("alt-.")],
            [
                Some(([true, true, false], "c".to_owned())),
                Some(([false, false, true], "enter".to_owned())),
                Some(([false, true, false], ".".to_owned())),
            ]
        );
    }
}
