//! The inbox, task and acceptance criteria indicators: what each shows, and what its popover lists.

use ob_gui_api::{Face, Tallies, Token};
use ob_gui_views::{FetchError, ViewKey};
use ob_proto::gui::{Inbox, TaskLeft, TaskStatus};

use crate::lucide::Lucide;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Inbox,
    Tasks,
    Criteria,
}

impl Kind {
    pub(crate) const ALL: [Self; 3] = [Self::Inbox, Self::Tasks, Self::Criteria];

    pub(crate) const fn icon(self) -> Lucide {
        match self {
            Self::Inbox => Lucide::Inbox,
            Self::Tasks => Lucide::ListChecks,
            Self::Criteria => Lucide::Target,
        }
    }

    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::Inbox => "Inbox",
            Self::Tasks => "Tasks",
            Self::Criteria => "Acceptance criteria",
        }
    }
}

/// Each state is a shape as well as a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    Nothing,
    Open,
    Blocked,
    Stuck,
    Done,
}

impl Mark {
    pub(crate) const fn shape(self) -> Option<Lucide> {
        match self {
            Self::Nothing | Self::Open => None,
            Self::Blocked => Some(Lucide::Hourglass),
            Self::Stuck => Some(Lucide::OctagonAlert),
            Self::Done => Some(Lucide::Check),
        }
    }

    pub(crate) const fn ink(self) -> Token {
        match self {
            Self::Nothing => Token::InkMuted,
            Self::Open => Token::InkBright,
            Self::Blocked => Token::StatusAttention,
            Self::Stuck => Token::StatusFailed,
            Self::Done => Token::StatusDone,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Indicator {
    pub(crate) kind: Kind,
    pub(crate) mark: Mark,
    /// Zero shows no count.
    pub(crate) count: u64,
}

pub(crate) fn indicators(face: &Face) -> [Indicator; 3] {
    let Tallies {
        inbox_stuck,
        left,
        blocked,
        acs_open,
        acs_settled,
    } = face.tallies;
    let inbox = match (inbox_stuck, face.inbox) {
        (1.., unread) => (Mark::Stuck, unread),
        (0, 0) => (Mark::Nothing, 0),
        (0, unread) => (Mark::Open, unread),
    };
    let listed = face.task_tally.is_some_and(|tally| tally.total > 0);
    let tasks = match (left, blocked) {
        (_, 1..) => (Mark::Blocked, left.saturating_add(blocked)),
        (1.., 0) => (Mark::Open, left),
        (0, 0) if listed => (Mark::Done, 0),
        (0, 0) => (Mark::Nothing, 0),
    };
    let criteria = match (acs_open, acs_settled) {
        (1.., _) => (Mark::Open, acs_open),
        (0, 1..) => (Mark::Done, 0),
        (0, 0) => (Mark::Nothing, 0),
    };
    let [first, second, third] = Kind::ALL;

    [(first, inbox), (second, tasks), (third, criteria)].map(|(kind, (mark, count))| Indicator {
        kind,
        mark,
        count,
    })
}

/// Which popover shows: a pinned one, else the one under the pointer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Peek {
    pinned: Option<Kind>,
    hovered: Option<Kind>,
    over_button: Option<Kind>,
    over_panel: bool,
}

impl Peek {
    pub(crate) fn open(self) -> Option<Kind> {
        let under = self.over_button.is_some() || self.over_panel;

        self.pinned.or_else(|| self.hovered.filter(|_| under))
    }

    pub(crate) fn pressed(self, kind: Kind) -> Self {
        match self.pinned {
            Some(pinned) if pinned == kind => Self::default(),
            _ => Self {
                pinned: Some(kind),
                ..self
            },
        }
    }

    /// Leaving a button forgets it only while it is still the one under the pointer.
    pub(crate) fn over_button(self, kind: Kind, over: bool) -> Self {
        if over {
            Self {
                over_button: Some(kind),
                hovered: Some(kind),
                ..self
            }
        } else {
            Self {
                over_button: self.over_button.filter(|held| *held != kind),
                ..self
            }
        }
    }

    pub(crate) const fn over_panel(self, over: bool) -> Self {
        Self {
            over_panel: over,
            ..self
        }
    }

    /// A press outside the panel; one on a button is that button's to handle.
    pub(crate) fn pressed_outside(self) -> Self {
        match self.over_button {
            Some(_) => self,
            None => Self::default(),
        }
    }
}

/// What the open popover last read for one workspace.
#[derive(Debug, Clone, Default)]
pub(crate) struct Held {
    pub(crate) tasks: Option<Result<TaskStatus, String>>,
    pub(crate) inbox: Option<Result<Inbox, String>>,
}

/// The popover of one workspace: which shows, and what it has read.
#[derive(Debug, Clone, Default)]
pub(crate) struct Watch {
    ws: String,
    peek: Peek,
    held: Held,
}

impl Watch {
    /// Another workspace starts with nothing open or read.
    pub(crate) fn changed(self, ws: &str, change: impl FnOnce(Peek) -> Peek) -> Self {
        let kept = if self.ws == ws {
            self
        } else {
            Self {
                ws: ws.to_owned(),
                ..Self::default()
            }
        };

        Self {
            peek: change(kept.peek),
            ..kept
        }
    }

    pub(crate) fn shown(&self, ws: &str) -> Option<(Kind, Body)> {
        self.peek
            .open()
            .filter(|_| self.ws == ws)
            .map(|kind| (kind, body(kind, &self.held)))
    }

    /// The view the open popover lists.
    pub(crate) fn wanted(&self) -> Option<ViewKey> {
        self.peek.open().map(|kind| match kind {
            Kind::Inbox => ViewKey::Inbox(self.ws.clone()),
            Kind::Tasks | Kind::Criteria => ViewKey::Tasks(self.ws.clone()),
        })
    }

    /// Keeps a reply for this workspace; false for any other view.
    pub(crate) fn read(&mut self, key: &ViewKey, body: &Result<String, FetchError>) -> bool {
        let inbox = matches!(key, ViewKey::Inbox(ws) if *ws == self.ws);
        let tasks = matches!(key, ViewKey::Tasks(ws) if *ws == self.ws);
        if inbox {
            self.held.inbox = Some(parsed(body));
        }
        if tasks {
            self.held.tasks = Some(parsed(body));
        }

        inbox || tasks
    }
}

fn parsed<T: serde::de::DeserializeOwned>(body: &Result<String, FetchError>) -> Result<T, String> {
    body.as_ref()
        .map_err(ToString::to_string)
        .and_then(|text| serde_json::from_str(text).map_err(|error| format!("Bad reply: {error}")))
        .inspect_err(|why| log::warn!("indicator popover: {why}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) mark: Mark,
    pub(crate) title: String,
    pub(crate) note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Body {
    Loading,
    Empty(&'static str),
    /// Headed runs of lines; no run is empty.
    Listed(Vec<(&'static str, Vec<Line>)>),
}

/// Agent text, so no control byte reaches the window.
fn clean(text: &str) -> String {
    text.replace(char::is_control, " ")
}

fn age(secs: u64) -> String {
    match secs {
        0..60 => "just now".to_owned(),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

fn listed(runs: Vec<(&'static str, Vec<Line>)>, empty: &'static str) -> Body {
    let runs: Vec<_> = runs
        .into_iter()
        .filter(|(_, lines)| !lines.is_empty())
        .collect();

    if runs.is_empty() {
        Body::Empty(empty)
    } else {
        Body::Listed(runs)
    }
}

fn inbox_body(inbox: &Inbox) -> Body {
    let run = |read: bool| {
        inbox
            .events
            .iter()
            .filter(|event| event.read == read)
            .map(|event| {
                let mark = match (event.stuck, event.read) {
                    (true, _) => Mark::Stuck,
                    (false, false) => Mark::Open,
                    (false, true) => Mark::Nothing,
                };
                let gave = if event.stuck {
                    " · never reached it"
                } else {
                    ""
                };

                Line {
                    mark,
                    title: clean(&event.summary),
                    note: Some(format!(
                        "{} · {}{gave}",
                        clean(&event.category),
                        age(event.age_secs)
                    )),
                }
            })
            .collect()
    };

    listed(
        vec![("Unread", run(false)), ("Earlier", run(true))],
        "Nothing has been sent to this agent.",
    )
}

fn waits_on(status: &TaskStatus, ids: &[u64]) -> Option<String> {
    let title = |id: &u64| {
        let left = status.left.iter().map(|task| (task.id, &task.title));
        let blocked = status.blocked.iter().map(|task| (task.id, &task.title));

        let open = status.acs.open.iter().map(|task| (task.id, &task.title));

        left.chain(blocked)
            .chain(open)
            .find(|(held, _)| held == id)
            .map_or_else(|| format!("#{id}"), |(_, title)| clean(title))
    };

    (!ids.is_empty()).then(|| {
        let names: Vec<String> = ids.iter().map(title).collect();

        format!("waits on {}", names.join(", "))
    })
}

fn left_line(status: &TaskStatus, task: &TaskLeft) -> Line {
    let (mark, state) = match (task.failed, task.started) {
        (true, _) => (Mark::Stuck, Some("failed".to_owned())),
        (false, true) => (Mark::Open, Some("in progress".to_owned())),
        (false, false) => (Mark::Open, None),
    };
    let notes: Vec<String> = state
        .into_iter()
        .chain(waits_on(status, &task.waiting_on))
        .collect();

    Line {
        mark,
        title: clean(&task.title),
        note: (!notes.is_empty()).then(|| notes.join(" · ")),
    }
}

fn noted(mark: Mark, title: &str, note: Option<&str>) -> Line {
    Line {
        mark,
        title: clean(title),
        note: note.map(clean),
    }
}

fn task_body(status: &TaskStatus) -> Body {
    let left = status
        .left
        .iter()
        .map(|task| left_line(status, task))
        .collect();
    let blocked = status
        .blocked
        .iter()
        .map(|task| noted(Mark::Blocked, &task.title, task.note.as_deref()))
        .collect();

    listed(
        vec![("Left", left), ("Blocked", blocked)],
        "No task is left or blocked.",
    )
}

fn criteria_body(status: &TaskStatus) -> Body {
    let run = |mark, tasks: &[ob_proto::gui::TaskNoted]| {
        tasks
            .iter()
            .map(|task| noted(mark, &task.title, task.note.as_deref()))
            .collect()
    };
    let acs = &status.acs;

    listed(
        vec![
            ("Open", run(Mark::Open, &acs.open)),
            ("Skipped", run(Mark::Blocked, &acs.skipped)),
            ("Met", run(Mark::Done, &acs.met)),
        ],
        "No acceptance criteria are recorded.",
    )
}

pub(crate) fn body(kind: Kind, held: &Held) -> Body {
    fn of<T>(read: Option<&Result<T, String>>, draw: fn(&T) -> Body) -> Body {
        match read {
            None => Body::Loading,
            Some(Err(_)) => Body::Empty("This could not be read."),
            Some(Ok(value)) => draw(value),
        }
    }

    match kind {
        Kind::Inbox => of(held.inbox.as_ref(), inbox_body),
        Kind::Tasks => of(held.tasks.as_ref(), task_body),
        Kind::Criteria => of(held.tasks.as_ref(), criteria_body),
    }
}

#[cfg(test)]
mod tests;
