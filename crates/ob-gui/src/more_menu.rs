use std::time::{Duration, Instant};

use ob_action::Action;
use ob_gui_api::control_ids::{
    ControlId, MORE_ADD_REPO, MORE_BUTTON, MORE_CLEAN_UP, MORE_EDITOR, MORE_FREEZE, MORE_HOLD,
    MORE_ITEM, MORE_MODEL, MORE_PR_AUTO, MORE_PR_NO_AUTO, MORE_PR_RERUN, MORE_PR_UPDATE,
    MORE_PR_WAKE, MORE_PR_WATCH, MORE_READY, MORE_RECHECK, MORE_RESTART, MORE_SESSION,
    MORE_TERMINAL, MORE_WELCOME,
};
use ob_gui_api::{Card, Header, HeaderPr};
use ob_gui_chat::CONTROLS;
use ob_gui_views::ActionCall;
use ob_gui_views::Fetch;
use ob_proto::gui::{AgentSettings, TopMenu, TopMenuPr, TopMenuPrAct, TopMenuPrEntry};
use serde_json::Value;

use crate::actions::DOWN;
use crate::agent_picker;
use crate::card_menu::held_word;
use crate::pr_merge;
use crate::status_bar::Server;

pub(crate) const ARM: Duration = Duration::from_secs(5);
const READING: &str = "reading\u{2026}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum More {
    Editor,
    Terminal,
    Item,
    Button(String),
    Model,
    Restart,
    Hold,
    AddRepo,
    Ready,
    Recheck,
    Pr(TopMenuPrAct),
    Freeze,
    CleanUp,
    /// The app's, not the workspace's.
    Welcome,
    /// A command of the running SDK view's session, by name.
    Session(&'static str),
}

impl More {
    pub(crate) const KEYED: [Self; 6] = [
        Self::Editor,
        Self::Item,
        Self::Model,
        Self::Restart,
        Self::Freeze,
        Self::CleanUp,
    ];

    pub(crate) const fn id(&self) -> &str {
        match self {
            Self::Editor => "more:editor",
            Self::Terminal => "more:terminal",
            Self::Item => "more:item",
            Self::Button(key) => key.as_str(),
            Self::Model => "more:model",
            Self::Restart => "more:restart",
            Self::Hold => "more:hold",
            Self::AddRepo => "more:add-repo",
            Self::Ready => "more:ready",
            Self::Recheck => "more:recheck",
            Self::Pr(TopMenuPrAct::Update) => "more:pr-update",
            Self::Pr(TopMenuPrAct::Rerun) => "more:pr-rerun",
            Self::Pr(TopMenuPrAct::Auto) => "more:pr-auto",
            Self::Pr(TopMenuPrAct::NoAuto) => "more:pr-no-auto",
            Self::Pr(TopMenuPrAct::Watch) => "more:pr-watch",
            Self::Pr(TopMenuPrAct::Wake) => "more:pr-wake",
            Self::Freeze => "more:freeze",
            Self::CleanUp => "more:clean-up",
            Self::Welcome => "more:welcome",
            Self::Session(name) => name,
        }
    }

    pub(crate) const fn control(&self) -> ControlId {
        match self {
            Self::Editor => MORE_EDITOR,
            Self::Terminal => MORE_TERMINAL,
            Self::Item => MORE_ITEM,
            Self::Button(_) => MORE_BUTTON,
            Self::Model => MORE_MODEL,
            Self::Restart => MORE_RESTART,
            Self::Hold => MORE_HOLD,
            Self::AddRepo => MORE_ADD_REPO,
            Self::Ready => MORE_READY,
            Self::Recheck => MORE_RECHECK,
            Self::Pr(TopMenuPrAct::Update) => MORE_PR_UPDATE,
            Self::Pr(TopMenuPrAct::Rerun) => MORE_PR_RERUN,
            Self::Pr(TopMenuPrAct::Auto) => MORE_PR_AUTO,
            Self::Pr(TopMenuPrAct::NoAuto) => MORE_PR_NO_AUTO,
            Self::Pr(TopMenuPrAct::Watch) => MORE_PR_WATCH,
            Self::Pr(TopMenuPrAct::Wake) => MORE_PR_WAKE,
            Self::Freeze => MORE_FREEZE,
            Self::CleanUp => MORE_CLEAN_UP,
            Self::Welcome => MORE_WELCOME,
            Self::Session(_) => MORE_SESSION,
        }
    }

    pub(crate) const fn title(&self) -> &'static str {
        match self {
            Self::Editor => "Open in editor",
            Self::Terminal => "Open in external terminal",
            Self::Item => "Open the work item",
            Self::Button(_) => "Button",
            Self::Model => "Model and effort",
            Self::Restart => "Restart the agent",
            Self::Hold => "Hold until a workspace or PR lets it go",
            Self::AddRepo => "Add a repo",
            Self::Ready => "Mark ready for review or convert to draft",
            Self::Recheck => "Rerun button status",
            Self::Pr(_) => "PR",
            Self::Freeze => "Icebox or thaw",
            Self::CleanUp => "Clean up",
            Self::Welcome => "Welcome",
            Self::Session(_) => "Session command",
        }
    }

    pub(crate) const fn leader_key(&self) -> Option<&'static str> {
        match self {
            Self::Editor => Some("e"),
            Self::Item => Some("w"),
            Self::Model => Some("M"),
            Self::Restart => Some("R"),
            Self::Freeze => Some("f"),
            Self::CleanUp => Some("X"),
            Self::Terminal
            | Self::Button(_)
            | Self::Hold
            | Self::AddRepo
            | Self::Ready
            | Self::Recheck
            | Self::Welcome
            | Self::Session(_)
            | Self::Pr(_) => None,
        }
    }

    pub(crate) fn of_leader_key(name: &str) -> Option<Self> {
        Self::KEYED
            .into_iter()
            .find(|more| more.leader_key() == Some(name))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) what: More,
    pub(crate) label: String,
    pub(crate) reason: Option<String>,
    pub(crate) note: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Facts<'a> {
    pub(crate) card: &'a Card,
    pub(crate) server: Server,
    pub(crate) header: &'a Header,
    pub(crate) settings: Option<&'a AgentSettings>,
    pub(crate) menu: Option<&'a Result<TopMenu, String>>,
    pub(crate) armed: bool,
    pub(crate) under_agent: bool,
    /// The workspace's SDK view has a running session.
    pub(crate) session: bool,
}

pub(crate) fn item_url(card: &Card) -> Option<&str> {
    card.face
        .item_url
        .as_deref()
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
}

pub(crate) fn read(fetch: &dyn Fetch, ws: &str) -> Result<TopMenu, String> {
    if ws.contains('/') {
        return Err(format!("{ws} is not a workspace name"));
    }
    let body = fetch
        .get(&format!("/view/menu/{ws}"))
        .map_err(|error| error.to_string())?;

    serde_json::from_str(&body).map_err(|error| format!("unreadable: {error}"))
}

pub(crate) fn armed(at: Option<&(String, Instant)>, ws: &str, now: Instant) -> bool {
    at.is_some_and(|(armed, at)| armed == ws && now.duration_since(*at) <= ARM)
}

fn row(what: More, label: impl Into<String>, reason: Option<String>) -> Row {
    Row {
        what,
        label: label.into(),
        reason,
        note: None,
    }
}

fn unread(menu: Option<&Result<TopMenu, String>>) -> Result<&TopMenu, String> {
    match menu {
        None => Err(READING.to_owned()),
        Some(Err(message)) => Err(message.clone()),
        Some(Ok(menu)) => Ok(menu),
    }
}

fn clean_up(facts: &Facts<'_>, down: Option<String>) -> Row {
    let label = if facts.armed {
        "Press again to clean up"
    } else {
        "Clean up"
    };
    let (reason, note) = match (down, unread(facts.menu)) {
        (Some(down), _) => (Some(down), None),
        (None, Err(unknown)) => (Some("workspace state not read".to_owned()), Some(unknown)),
        (None, Ok(menu)) => menu.kept.clone().map_or_else(
            || {
                let note = "Everything is merged and saved. This removes the workspace.";
                (None, Some(note.to_owned()))
            },
            |kept| (Some("blocked".to_owned()), Some(kept)),
        ),
    };

    Row {
        note,
        ..row(More::CleanUp, label, reason)
    }
}

fn ready(header: &Header, down: Option<String>) -> Row {
    let draft = crate::pr_header::lead(header).is_some_and(|pr| pr.draft);
    let label = if draft {
        "Mark ready for review"
    } else {
        "Convert to draft"
    };
    let reason = down.or_else(|| pr_merge::draft_call(header).err().map(str::to_owned));

    row(More::Ready, label, reason)
}

const PERSON_ONLY: &str = "only a person can do this";

pub(crate) fn lead_pr<'a>(
    header: &'a Header,
    menu: &'a TopMenu,
) -> Option<(&'a HeaderPr, &'a TopMenuPr)> {
    let lead = crate::pr_header::lead(header)?;
    let offered = menu.prs.iter().find(|pr| pr.url == lead.url)?;

    Some((lead, offered))
}

const fn held(pr: &HeaderPr, act: TopMenuPrAct) -> Option<&'static str> {
    match act {
        TopMenuPrAct::Update | TopMenuPrAct::Rerun | TopMenuPrAct::Auto if !pr.claimed => {
            Some("not claimed by this workspace")
        }
        TopMenuPrAct::Auto if pr.stack.len() > 1 => Some("stacked: use gh stack"),
        TopMenuPrAct::Update
        | TopMenuPrAct::Rerun
        | TopMenuPrAct::Auto
        | TopMenuPrAct::NoAuto
        | TopMenuPrAct::Watch
        | TopMenuPrAct::Wake => None,
    }
}

fn pr_row(pr: &HeaderPr, entry: &TopMenuPrEntry, down: Option<String>, under_agent: bool) -> Row {
    let person = (under_agent && entry.act == TopMenuPrAct::Auto).then(|| PERSON_ONLY.to_owned());

    row(
        More::Pr(entry.act),
        entry.label.clone(),
        down.or(person)
            .or_else(|| held(pr, entry.act).map(str::to_owned))
            .or_else(|| entry.refused.clone()),
    )
}

pub(crate) fn pr_call(
    header: &Header,
    menu: &TopMenu,
    act: TopMenuPrAct,
) -> Result<ActionCall, String> {
    let (shown, pr) = lead_pr(header, menu).ok_or("no PR")?;
    if let Some(why) = held(shown, act) {
        return Err(why.to_owned());
    }
    let entry = pr
        .entries
        .iter()
        .find(|entry| entry.act == act)
        .ok_or("the PR changed; not done")?;
    if let Some(why) = &entry.refused {
        return Err(why.clone());
    }
    let (action, with_head) = match act {
        TopMenuPrAct::Update => (Action::PrUpdate, true),
        TopMenuPrAct::Rerun => (Action::PrRerun, true),
        TopMenuPrAct::Auto => (Action::PrAuto, true),
        TopMenuPrAct::NoAuto => (Action::PrNoAuto, true),
        TopMenuPrAct::Watch => (Action::WatchToggle, false),
        TopMenuPrAct::Wake => (Action::WatchWake, false),
    };
    let head = shown
        .head
        .clone()
        .or_else(|| pr.head.clone())
        .filter(|_| with_head);
    let args = std::iter::once(("ref", pr.reference.clone()))
        .chain(head.map(|head| ("head", head)))
        .map(|(key, value)| (key.to_owned(), Value::from(value)))
        .collect();

    Ok(ActionCall { action, args })
}

fn model(settings: Option<&AgentSettings>, held: Option<String>) -> Row {
    let words = settings.map(|settings| agent_picker::picker(settings, None).words());
    let label = words.map_or_else(
        || More::Model.title().to_owned(),
        |words| format!("{} \u{b7} {words}", More::Model.title()),
    );
    let reason = held.or_else(|| settings.is_none().then(|| "no model to pick".to_owned()));

    row(More::Model, label, reason)
}

pub(crate) fn rows(facts: &Facts<'_>) -> Vec<Row> {
    let card = facts.card;
    let down = (facts.server == Server::Disconnected).then(|| DOWN.to_owned());
    let menu = unread(facts.menu);
    let editor = menu.as_ref().ok().and_then(|menu| menu.editor.as_ref());
    let no_editor = menu.as_ref().map_or_else(
        |why| Some(why.clone()),
        |menu| menu.editor.is_none().then(|| "no editor set".to_owned()),
    );
    let item = card.face.item.as_deref().unwrap_or("the work item");
    let mut rows = vec![
        row(
            More::Editor,
            editor.map_or_else(
                || More::Editor.title().to_owned(),
                |editor| format!("Open in {}", editor.name),
            ),
            no_editor,
        ),
        row(
            More::Terminal,
            More::Terminal.title(),
            menu.as_ref().err().cloned(),
        ),
        row(
            More::Item,
            format!("Open {item}"),
            item_url(card).is_none().then(|| "no item link".to_owned()),
        ),
    ];
    rows.extend(menu.iter().flat_map(|menu| &menu.buttons).map(|button| {
        row(
            More::Button(button.key.clone()),
            button.label.clone(),
            down.clone(),
        )
    }));
    let frozen = card.iceboxed.then(|| held_word(card).to_owned());
    rows.push(row(More::Recheck, More::Recheck.title(), down.clone()));
    rows.push(model(
        facts.settings,
        down.clone().or_else(|| frozen.clone()),
    ));
    rows.push(row(
        More::Restart,
        More::Restart.title(),
        down.clone().or_else(|| frozen.clone()),
    ));
    for what in [More::Hold, More::AddRepo] {
        let title = what.title();
        rows.push(row(what, title, down.clone().or_else(|| frozen.clone())));
    }
    rows.extend(
        CONTROLS
            .iter()
            .filter(|_| facts.session)
            .map(|&(name, words)| row(More::Session(name), words, down.clone())),
    );
    rows.push(ready(facts.header, down.clone()));
    rows.extend(
        menu.iter()
            .filter_map(|menu| lead_pr(facts.header, menu))
            .flat_map(|(shown, pr)| pr.entries.iter().map(move |entry| (shown, entry)))
            .map(|(shown, entry)| pr_row(shown, entry, down.clone(), facts.under_agent)),
    );
    rows.push(row(More::Welcome, More::Welcome.title(), None));
    let thaw = if card.iceboxed { "Thaw" } else { "Icebox" };
    rows.push(row(More::Freeze, thaw, down.clone()));
    rows.push(clean_up(facts, down));

    rows
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use ob_action::Action;
    use ob_gui_api::{Activity, Card, Face, Header, HeaderPr, HeaderRepo};
    use ob_proto::gui::{
        AgentSettings, Setting, SettingSource, TopEditor, TopMenu, TopMenuButton, TopMenuPr,
        TopMenuPrAct, TopMenuPrEntry,
    };
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::{ARM, Facts, More, Row, armed, pr_call, rows};
    use crate::status_bar::Server;

    const URL: &str = "https://github.com/acme/app/pull/12";

    fn card(iceboxed: bool) -> Card {
        Card {
            ws: "w1".to_owned(),
            activity: Activity::Idle,
            claims: Vec::new(),
            iceboxed,
            blocked: false,
            review: false,
            group: None,
            waiting_since: None,
            face: Face {
                item: Some("#7".to_owned()),
                item_url: Some("https://github.com/acme/app/issues/7".to_owned()),
                ..Face::default()
            },
            block: None,
            tasks: None,
            since: None,
            background: false,
        }
    }

    fn menu(kept: Option<&str>) -> TopMenu {
        TopMenu {
            ws: "w1".to_owned(),
            dir: "/w1".to_owned(),
            editor: Some(TopEditor {
                name: "zed".to_owned(),
                argv: vec!["zed".to_owned()],
            }),
            projects: Vec::new(),
            kept: kept.map(str::to_owned),
            buttons: vec![TopMenuButton {
                key: "app/check".to_owned(),
                label: "Run the check".to_owned(),
            }],
            keys: Vec::new(),
            prs: Vec::new(),
        }
    }

    fn built(card: &Card, server: Server, menu: Option<&Result<TopMenu, String>>) -> Vec<Row> {
        rows(&Facts {
            card,
            server,
            header: &Header::default(),
            settings: None,
            menu,
            armed: false,
            under_agent: false,
            session: false,
        })
    }

    fn told(rows: &[Row]) -> Vec<(&str, Option<&str>)> {
        rows.iter()
            .map(|row| (row.label.as_str(), row.reason.as_deref()))
            .collect()
    }

    #[test]
    fn the_menu_lists_what_the_top_pane_offers_and_says_why_an_entry_cannot_act() {
        let kept = Ok(menu(Some("w1 has unpushed commits")));
        let entries = built(&card(false), Server::Connected, Some(&kept));

        assert_eq!(
            told(&entries),
            [
                ("Open in zed", None),
                ("Open in external terminal", None),
                ("Open #7", None),
                ("Run the check", None),
                ("Rerun button status", None),
                ("Model and effort", Some("no model to pick")),
                ("Restart the agent", None),
                ("Hold until a workspace or PR lets it go", None),
                ("Add a repo", None),
                ("Convert to draft", Some("no PR")),
                ("Welcome", None),
                ("Icebox", None),
                ("Clean up", Some("blocked")),
            ]
        );
        assert_eq!(
            entries.last().and_then(|row| row.note.as_deref()),
            Some("w1 has unpushed commits")
        );
    }

    fn headed() -> Header {
        Header {
            repos: vec![HeaderRepo {
                repo: "app".to_owned(),
                prs: vec![HeaderPr {
                    url: URL.to_owned(),
                    claimed: true,
                    head: Some("abc123".to_owned()),
                    ..HeaderPr::default()
                }],
            }],
            ..Header::default()
        }
    }

    fn with_pr(entries: &[(TopMenuPrAct, Option<&str>)]) -> TopMenu {
        TopMenu {
            prs: vec![TopMenuPr {
                url: URL.to_owned(),
                reference: "acme/app#12".to_owned(),
                head: Some("abc123".to_owned()),
                watch: None,
                flagged: None,
                entries: entries
                    .iter()
                    .map(|(act, refused)| TopMenuPrEntry {
                        act: *act,
                        label: format!("{act:?}"),
                        refused: refused.map(str::to_owned),
                    })
                    .collect(),
            }],
            ..menu(None)
        }
    }

    fn session_command(row: &Row) -> Option<&'static str> {
        match row.what {
            More::Session(name) => Some(name),
            More::Editor
            | More::Terminal
            | More::Item
            | More::Button(_)
            | More::Model
            | More::Restart
            | More::Hold
            | More::AddRepo
            | More::Ready
            | More::Recheck
            | More::Pr(_)
            | More::Freeze
            | More::CleanUp
            | More::Welcome => None,
        }
    }

    #[test]
    fn a_running_session_adds_its_commands() {
        let card = card(false);
        let commands = |session| {
            rows(&Facts {
                card: &card,
                server: Server::Connected,
                header: &Header::default(),
                settings: None,
                menu: None,
                armed: false,
                under_agent: false,
                session,
            })
            .iter()
            .filter_map(session_command)
            .collect::<Vec<_>>()
        };

        assert_eq!(
            (commands(true), commands(false)),
            (vec!["clear", "compact", "context", "usage"], vec![])
        );
    }

    #[test]
    fn the_lead_prs_entries_carry_the_servers_refusal_and_auto_merge_needs_a_person() {
        let read = Ok(with_pr(&[
            (TopMenuPrAct::Update, None),
            (TopMenuPrAct::Rerun, Some("behind base")),
            (TopMenuPrAct::Auto, None),
        ]));
        let entries = rows(&Facts {
            card: &card(false),
            server: Server::Connected,
            header: &headed(),
            settings: None,
            menu: Some(&read),
            armed: false,
            under_agent: true,
            session: false,
        });
        let prs: Vec<(&str, Option<&str>)> = told(&entries)
            .into_iter()
            .zip(&entries)
            .filter(|(_, row)| matches!(row.what, More::Pr(_)))
            .map(|(told, _)| told)
            .collect();

        assert_eq!(
            prs,
            [
                ("Update", None),
                ("Rerun", Some("behind base")),
                ("Auto", Some("only a person can do this")),
            ]
        );
    }

    #[test]
    fn a_chosen_entry_is_one_action_and_a_refused_one_is_not_sent() {
        let menu = with_pr(&[
            (TopMenuPrAct::Update, None),
            (TopMenuPrAct::Wake, None),
            (TopMenuPrAct::Rerun, Some("no")),
        ]);
        let sent = |act| {
            pr_call(&headed(), &menu, act).map(|call| (call.action, Value::Object(call.args)))
        };

        assert_eq!(
            sent(TopMenuPrAct::Update),
            Ok((
                Action::PrUpdate,
                json!({"ref": "acme/app#12", "head": "abc123"})
            ))
        );
        assert_eq!(
            sent(TopMenuPrAct::Wake),
            Ok((Action::WatchWake, json!({"ref": "acme/app#12"})))
        );
        assert_eq!(sent(TopMenuPrAct::Rerun), Err("no".to_owned()));
    }

    #[test]
    fn an_unclaimed_or_stacked_pr_is_held_back_and_the_shown_head_is_sent() {
        let menu = with_pr(&[(TopMenuPrAct::Update, None), (TopMenuPrAct::Auto, None)]);
        let sent = |claimed: bool, stack: &[u64], act| {
            let mut header = headed();
            for pr in header.repos.iter_mut().flat_map(|repo| &mut repo.prs) {
                pr.claimed = claimed;
                pr.stack = stack.to_vec();
                pr.head = Some("def456".to_owned());
            }
            pr_call(&header, &menu, act).map(|call| Value::Object(call.args))
        };

        assert_eq!(
            [
                sent(false, &[], TopMenuPrAct::Update),
                sent(true, &[11, 12], TopMenuPrAct::Auto),
                sent(true, &[11, 12], TopMenuPrAct::Update),
            ],
            [
                Err("not claimed by this workspace".to_owned()),
                Err("stacked: use gh stack".to_owned()),
                Ok(json!({"ref": "acme/app#12", "head": "def456"})),
            ]
        );
    }

    #[test]
    fn a_down_server_refuses_what_needs_it() {
        let read = Ok(menu(None));
        let entries = built(&card(true), Server::Disconnected, Some(&read));
        let refused: Vec<&More> = entries
            .iter()
            .filter(|row| row.reason.as_deref() == Some("server disconnected"))
            .map(|row| &row.what)
            .collect();

        assert_eq!(
            refused,
            [
                &More::Button("app/check".to_owned()),
                &More::Recheck,
                &More::Model,
                &More::Restart,
                &More::Hold,
                &More::AddRepo,
                &More::Ready,
                &More::Freeze,
                &More::CleanUp,
            ]
        );
    }

    #[test]
    fn the_model_entry_names_what_the_agent_starts_on() {
        let setting = |value: &str| Setting {
            value: Some(value.to_owned()),
            source: SettingSource::Role,
            base: None,
        };
        let settings = AgentSettings {
            error: None,
            model: setting("opus"),
            effort: setting("high"),
            pending: false,
            reason: None,
        };
        let entries = rows(&Facts {
            card: &card(false),
            server: Server::Connected,
            header: &Header::default(),
            settings: Some(&settings),
            menu: None,
            armed: false,
            under_agent: false,
            session: false,
        });
        let model = entries
            .iter()
            .find(|row| row.what == More::Model)
            .map(|row| (row.label.as_str(), row.reason.as_deref()));

        assert_eq!(model, Some(("Model and effort \u{b7} Opus, High", None)));
    }

    #[test]
    fn nothing_is_offered_for_cleanup_until_the_menu_is_read() {
        let failed = Err("no view".to_owned());
        for (read, why) in [(None, "reading…"), (Some(&failed), "no view")] {
            let entries = built(&card(false), Server::Connected, read);
            let clean_up = entries
                .last()
                .map(|row| (row.reason.as_deref(), row.note.as_deref()));

            assert_eq!(
                clean_up,
                Some((Some("workspace state not read"), Some(why)))
            );
        }
    }

    #[test]
    fn a_second_press_counts_only_on_the_same_workspace_and_in_time() {
        let start = Instant::now();
        let first = ("w1".to_owned(), start);
        let late = start + ARM + ARM;

        assert_eq!(
            [
                armed(Some(&first), "w1", start),
                armed(Some(&first), "w2", start),
                armed(Some(&first), "w1", late),
                armed(None, "w1", start),
            ],
            [true, false, false, false]
        );
    }
}
