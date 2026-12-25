use std::time::{Duration, Instant};

use ob_gui_api::{Card, Header};
use ob_gui_views::Fetch;
use ob_proto::gui::TopMenu;

use crate::actions::DOWN;
use crate::pr_merge;
use crate::status_bar::Server;

pub(crate) const ARM: Duration = Duration::from_secs(5);
const READING: &str = "still reading";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum More {
    Editor,
    Terminal,
    Item,
    Button(String),
    Restart,
    Ready,
    Freeze,
    CleanUp,
}

impl More {
    pub(crate) const KEYED: [Self; 6] = [
        Self::Editor,
        Self::Terminal,
        Self::Item,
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
            Self::Restart => "more:restart",
            Self::Ready => "more:ready",
            Self::Freeze => "more:freeze",
            Self::CleanUp => "more:clean-up",
        }
    }

    pub(crate) const fn title(&self) -> &'static str {
        match self {
            Self::Editor => "Open in editor",
            Self::Terminal => "Open in your terminal",
            Self::Item => "Open the work item",
            Self::Button(_) => "Button",
            Self::Restart => "Restart the agent",
            Self::Ready => "Ready for review or back to draft",
            Self::Freeze => "Freeze or thaw",
            Self::CleanUp => "Clean up",
        }
    }

    pub(crate) const fn leader_key(&self) -> Option<&'static str> {
        match self {
            Self::Editor => Some("e"),
            Self::Terminal => Some("t"),
            Self::Item => Some("w"),
            Self::Restart => Some("R"),
            Self::Freeze => Some("f"),
            Self::CleanUp => Some("X"),
            Self::Button(_) | Self::Ready => None,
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
    pub(crate) menu: Option<&'a Result<TopMenu, String>>,
    pub(crate) armed: bool,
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
        (None, Err(unknown)) => (Some("cannot tell yet".to_owned()), Some(unknown)),
        (None, Ok(menu)) => menu.kept.clone().map_or_else(
            || {
                let note = "Everything is merged and saved. This removes the workspace.";
                (None, Some(note.to_owned()))
            },
            |kept| (Some("not yet".to_owned()), Some(kept)),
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
        "Ready for review"
    } else {
        "Back to draft"
    };
    let reason = down.or_else(|| pr_merge::draft_call(header).err().map(str::to_owned));

    row(More::Ready, label, reason)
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
    rows.extend(
        menu.iter()
            .flat_map(|menu| &menu.buttons)
            .map(|button| {
                row(
                    More::Button(button.key.clone()),
                    button.label.clone(),
                    down.clone(),
                )
            }),
    );
    let frozen = card.iceboxed.then(|| "frozen".to_owned());
    rows.push(row(
        More::Restart,
        More::Restart.title(),
        down.clone().or(frozen),
    ));
    rows.push(ready(facts.header, down.clone()));
    let thaw = if card.iceboxed { "Thaw" } else { "Freeze" };
    rows.push(row(More::Freeze, thaw, down.clone()));
    rows.push(clean_up(facts, down));

    rows
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use ob_gui_api::{Activity, Card, Face, Header};
    use ob_proto::gui::{TopEditor, TopMenu, TopMenuButton};
    use pretty_assertions::assert_eq;

    use super::{ARM, Facts, More, Row, armed, rows};
    use crate::status_bar::Server;

    fn card(iceboxed: bool) -> Card {
        Card {
            ws: "w1".to_owned(),
            activity: Activity::Idle,
            claims: Vec::new(),
            iceboxed,
            blocked: false,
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
            kept: kept.map(str::to_owned),
            buttons: vec![TopMenuButton {
                key: "app/check".to_owned(),
                label: "Run the check".to_owned(),
            }],
        }
    }

    fn built(card: &Card, server: Server, menu: Option<&Result<TopMenu, String>>) -> Vec<Row> {
        rows(&Facts {
            card,
            server,
            header: &Header::default(),
            menu,
            armed: false,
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
                ("Open in your terminal", None),
                ("Open #7", None),
                ("Run the check", None),
                ("Restart the agent", None),
                ("Back to draft", Some("no pull request")),
                ("Freeze", None),
                ("Clean up", Some("not yet")),
            ]
        );
        assert_eq!(
            entries.last().and_then(|row| row.note.as_deref()),
            Some("w1 has unpushed commits")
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
                &More::Restart,
                &More::Ready,
                &More::Freeze,
                &More::CleanUp,
            ]
        );
    }

    #[test]
    fn nothing_is_offered_for_cleanup_until_the_menu_is_read() {
        let failed = Err("no view".to_owned());
        for (read, why) in [(None, "still reading"), (Some(&failed), "no view")] {
            let entries = built(&card(false), Server::Connected, read);
            let clean_up = entries.last().map(|row| {
                (row.reason.as_deref(), row.note.as_deref())
            });

            assert_eq!(clean_up, Some((Some("cannot tell yet"), Some(why))));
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
