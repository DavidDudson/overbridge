//! What the Inbox panel says: its counts, and a row for each message under "Unread" and "Earlier".

use std::cmp::Reverse;
use std::collections::BTreeMap;

use jiff::Timestamp;
use ob_gui_api::{Header, PrState, Token};
use ob_proto::gui::{Inbox, InboxRoute, InboxRow, InboxSender, TopMenu, TopWatch};

use crate::indicators::{NOTHING, age, clean};
use crate::lucide::Lucide;
use crate::more_menu::lead_pr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    pub(crate) id: String,
    /// The kind, as a shape and a colour.
    pub(crate) icon: Lucide,
    pub(crate) ink: Token,
    pub(crate) summary: String,
    /// Sender, age and delivery, in that order.
    pub(crate) line: String,
    pub(crate) open: bool,
    /// The body, how it arrived and the report file.
    pub(crate) detail: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Body {
    Said(&'static str),
    /// Headed runs; no run is empty.
    Listed(Vec<(&'static str, Vec<Message>)>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Panel {
    /// Beside the title; empty until the inbox is read.
    pub(crate) head: String,
    pub(crate) body: Body,
}

/// `chosen` holds the rows the user opened or closed; the others are open while unread.
pub(crate) fn panel(
    read: Option<&Inbox>,
    chosen: &BTreeMap<String, bool>,
    now: Timestamp,
) -> Panel {
    let Some(inbox) = read else {
        return Panel {
            head: String::new(),
            body: Body::Said("Loading"),
        };
    };
    let now_ms = u64::try_from(now.as_millisecond()).unwrap_or_default();
    let run = |read: bool| {
        let mut events: Vec<&InboxRow> = inbox
            .events
            .iter()
            .filter(|event| event.read == read)
            .collect();
        // unread by kind, then newest first; earlier ones keep the order served
        if !read {
            events.sort_by_key(|event| {
                let rank = ob_fs::inbox::priority_of(&event.category).unwrap_or(u8::MAX);

                (rank, Reverse(event.at_ms))
            });
        }

        events
            .into_iter()
            .map(|event| message(event, chosen, now_ms))
            .collect::<Vec<_>>()
    };
    let unread = inbox.events.iter().filter(|event| !event.read).count();
    let runs: Vec<_> = [("Unread", run(false)), ("Earlier", run(true))]
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .collect();
    let body = if runs.is_empty() {
        Body::Said(NOTHING)
    } else {
        Body::Listed(runs)
    };

    Panel {
        head: format!("{unread} unread · {} handled", inbox.handled),
        body,
    }
}

/// The line at the foot of the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WatchLine {
    pub(crate) words: String,
    pub(crate) ink: Token,
    /// Whether the menu's watch entry belongs beside the words.
    pub(crate) acts: bool,
}

fn still(words: &str) -> WatchLine {
    WatchLine {
        words: words.to_owned(),
        ink: Token::InkMuted,
        acts: false,
    }
}

/// States the pull request the More menu acts on: in a stack, the current layer.
pub(crate) fn watch_line(
    header: Option<&Header>,
    menu: Option<&Result<TopMenu, String>>,
) -> WatchLine {
    let Some(header) = header else {
        return still("Reading\u{2026}");
    };
    let Some(lead) = crate::pr_header::lead(header) else {
        return still("Watching starts once it has a pull request.");
    };
    if lead.state == PrState::Merged {
        return still("Merged, so it is no longer watched.");
    }
    if lead.state == PrState::Closed {
        return still("Closed, so it is not watched.");
    }
    let Some(read) = menu else {
        return still("Reading\u{2026}");
    };
    let watch = read
        .as_ref()
        .ok()
        .and_then(|menu| lead_pr(header, menu))
        .and_then(|(_, offered)| offered.watch);
    let layer = lead.layer.map_or_else(String::new, |layer| {
        format!(" (layer {} of {})", layer.number, layer.of)
    });
    let name = format!("#{}{layer}", lead.number);
    let (words, ink) = match watch {
        Some(TopWatch::Watching | TopWatch::Stuck) => (format!("Watching {name}"), Token::InkMuted),
        Some(TopWatch::Paused) => (
            format!("Watching {name} is paused."),
            Token::StatusAttention,
        ),
        Some(TopWatch::Off) => (
            format!("Not watching {name}. It won't hear about CI, conflicts or reviews."),
            Token::InkMuted,
        ),
        Some(TopWatch::Pending) => (
            format!("Not watching {name} yet. The watch takes it once the workspace finishes."),
            Token::InkMuted,
        ),
        Some(TopWatch::Unknown) | None => {
            (format!("Watch state of {name} unknown."), Token::InkMuted)
        }
    };

    WatchLine {
        words,
        ink,
        acts: true,
    }
}

fn kind(category: &str) -> (Lucide, Token) {
    match category {
        "conflict" => (Lucide::GitMerge, Token::StatusFailed),
        "ci-failure" => (Lucide::CircleX, Token::StatusFailed),
        "review-feedback" => (Lucide::MessageSquare, Token::StatusAttention),
        "check-result" => (Lucide::ListChecks, Token::InkBright),
        "next-stack" => (Lucide::Layers, Token::InkBright),
        "login" => (Lucide::TriangleAlert, Token::StatusAttention),
        "wait" => (Lucide::Hourglass, Token::InkBright),
        "message" | "agent-done" => (Lucide::MessageSquare, Token::InkBright),
        _ => (Lucide::Inbox, Token::InkMuted),
    }
}

const fn sender(sender: InboxSender) -> Option<&'static str> {
    match sender {
        InboxSender::Watch => Some("Watch"),
        InboxSender::CheckQueue => Some("Check queue"),
        InboxSender::Orchestrator => Some("Orchestrator"),
        InboxSender::You => Some("You"),
        InboxSender::Agent => Some("Background agent"),
        InboxSender::Unknown => None,
    }
}

/// The route the message took, in words.
const fn delivery(event: &InboxRow) -> &'static str {
    match (event.read, event.stuck, event.route) {
        (false, true, _) => "never reached it",
        (false, false, _) => "not delivered yet",
        (true, _, Some(InboxRoute::ToolCall)) => "delivered during a tool call",
        (true, _, Some(InboxRoute::TurnEnd)) => "delivered at the end of a turn",
        (true, _, Some(InboxRoute::Prompt)) => "delivered with a prompt",
        (true, _, Some(InboxRoute::Wait)) => "delivered to a waiting call",
        (true, _, Some(InboxRoute::Wake)) => "delivered by waking the agent",
        (true, _, Some(InboxRoute::Unknown) | None) => "handled",
    }
}

fn message(event: &InboxRow, chosen: &BTreeMap<String, bool>, now_ms: u64) -> Message {
    let (icon, ink) = kind(&event.category);
    let line: Vec<String> = event
        .sender
        .and_then(sender)
        .map(str::to_owned)
        .into_iter()
        .chain([since(event.at_ms, now_ms), delivery(event).to_owned()])
        .collect();
    let arrived = event.read_at_ms.map_or_else(
        || format!("How it arrived: {}", delivery(event)),
        |read| {
            format!(
                "How it arrived: {}, {}",
                delivery(event),
                since(read, now_ms)
            )
        },
    );
    let report = event
        .report_path
        .as_deref()
        .map(|path| format!("Report: {}", clean(path)));
    // the body keeps its lines; no other control byte reaches the window
    let body = event
        .body
        .lines()
        .map(clean)
        .filter(|line| !line.trim().is_empty());

    Message {
        id: event.id.clone(),
        icon,
        ink,
        summary: clean(&event.summary),
        line: line.join(" · "),
        open: chosen.get(&event.id).copied().unwrap_or(!event.read),
        detail: body.chain([arrived]).chain(report).collect(),
    }
}

#[cfg(test)]
#[path = "inbox_panel_tests.rs"]
mod tests;

fn since(at_ms: u64, now_ms: u64) -> String {
    age(now_ms.saturating_sub(at_ms) / 1000)
}
