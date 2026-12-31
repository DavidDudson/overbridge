//! Who sends what into an inbox, stored without opening a task.

use std::path::Path;

use ob_fs::Pace;
use ob_fs::inbox::{self, Draft, Seal};

use crate::ship;

/// Who added an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sender {
    Watch,
    CheckQueue,
    Orchestrator,
    You,
    Agent,
}

impl Sender {
    /// The spelling the inbox file keeps.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Watch => "watch",
            Self::CheckQueue => "check-queue",
            Self::Orchestrator => "orchestrator",
            Self::You => "you",
            Self::Agent => "agent",
        }
    }

    /// Who ran a command: a person, else the orchestrator tab's agent or another one.
    #[must_use]
    pub fn of_caller(under_agent: bool, tab: Option<&str>) -> Self {
        match (under_agent, tab) {
            (false, _) => Self::You,
            (true, Some("@root")) => Self::Orchestrator,
            (true, _) => Self::Agent,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Notice {
    /// A watch task, such as review comments.
    Task,
    Conflict,
    Ci,
    /// The user asked for a proposal to change.
    Proposal,
    /// Something overbridge did to the workspace.
    Info,
    /// Sent with `overbridge send` or a `send` binding, by the user or an agent.
    Message(Sender),
}

impl Notice {
    const fn category(self) -> (&'static str, &'static str) {
        match self {
            Self::Task => ("review-feedback", "a task from the overbridge watch"),
            Self::Conflict => ("conflict", "a task from the overbridge watch"),
            Self::Ci => ("ci-failure", "a task from the overbridge watch"),
            Self::Proposal => ("review-feedback", "a change to your proposal"),
            Self::Info => ("info", "a notice from overbridge"),
            Self::Message(_) => ("message", "a message sent with overbridge send"),
        }
    }

    const fn sender(self) -> Sender {
        match self {
            Self::Task | Self::Conflict | Self::Ci | Self::Info => Sender::Watch,
            Self::Proposal => Sender::You,
            Self::Message(sender) => sender,
        }
    }

    const fn draft(self, body: &str) -> Draft<'_> {
        let (category, summary) = self.category();

        Draft {
            category,
            summary,
            body,
            sender: self.sender().key(),
            why: None,
            fresh: false,
            // A delivery may cut a long message.
            keep_report: matches!(self, Self::Message(_)),
        }
    }
}

const fn unsealed(_: &str, _: u64) -> Option<Seal> {
    None
}

/// The new id; none when it was not written.
#[must_use]
pub fn push(meta: &Path, ws: &str, notice: Notice, body: &str, pace: &impl Pace) -> Option<String> {
    inbox::push(meta, ws, (&notice.draft(body), unsealed), pace)
}

/// [`push`] for an event whose workspace should start a new conversation when it is thawed for it.
#[must_use]
pub fn push_fresh(
    meta: &Path,
    ws: &str,
    notice: Notice,
    body: &str,
    pace: &impl Pace,
) -> Option<String> {
    let draft = Draft {
        fresh: true,
        ..notice.draft(body)
    };

    inbox::push(meta, ws, (&draft, unsealed), pace)
}

/// Add the message a person typed or pressed in a frontend: a ship request is signed, so the agent need not ask about it.
///
/// Call it only from a person's key press or the daemon's human action, never from a command an agent can run.
#[must_use]
pub fn push_typed(meta: &Path, ws: &str, body: &str, pace: &impl Pace) -> Option<String> {
    let draft = Notice::Message(Sender::You).draft(body);
    let seal = |id: &str, at_ms| ship::seal(meta, ws, body, id, at_ms);

    inbox::push(meta, ws, (&draft, seal), pace)
}

/// A summary and a reason a sender gives an event, in place of its category's own summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label<'a> {
    pub summary: &'a str,
    pub why: &'a str,
}

/// [`push`] for an event a person reads by what it is about.
#[must_use]
pub fn push_labelled(
    meta: &Path,
    ws: &str,
    (notice, body): (Notice, &str),
    label: Label<'_>,
    pace: &impl Pace,
) -> Option<String> {
    let draft = Draft {
        summary: label.summary,
        why: Some(label.why),
        ..notice.draft(body)
    };

    inbox::push(meta, ws, (&draft, unsealed), pace)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ob_fs::SystemPace;
    use ob_fs::inbox::{Delivery, Route, read};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ship::take_unread;

    #[test]
    fn a_long_message_is_kept_whole_in_a_file() {
        let meta = tempfile::tempdir().unwrap();
        let body = "y".repeat(2000);

        assert!(
            push(
                meta.path(),
                "w1",
                Notice::Message(Sender::You),
                &body,
                &SystemPace
            )
            .is_some()
        );
        let got = take_unread(
            meta.path(),
            "w1",
            Delivery {
                limit: 1000,
                now_ms: 9,
                route: &|_| Route::ToolCall,
            },
            &SystemPace,
        )
        .unwrap()
        .unwrap();

        let report = got
            .lines()
            .find_map(|line| line.strip_prefix("full output: "));
        assert_eq!(fs::read_to_string(report.unwrap()).unwrap(), body);
    }

    #[test]
    fn a_pushed_notice_is_taken_with_its_body() {
        let meta = tempfile::tempdir().unwrap();

        assert!(push(meta.path(), "w1", Notice::Task, "fix CI", &SystemPace).is_some());

        let got = take_unread(
            meta.path(),
            "w1",
            Delivery {
                limit: 1000,
                now_ms: 9,
                route: &|_| Route::ToolCall,
            },
            &SystemPace,
        )
        .unwrap();
        let id = read(meta.path(), "w1")[0].id.clone();
        let want = format!(
            "[review-feedback] a task from the overbridge watch\nacknowledge: overbridge inbox ack {id}\nfix CI"
        );
        assert_eq!(got, Some(want));
    }

    #[test]
    fn a_caller_is_a_person_the_orchestrator_or_an_agent() {
        let got = [(false, Some("@root")), (true, Some("@root")), (true, None)]
            .map(|(agent, tab)| Sender::of_caller(agent, tab).key());

        assert_eq!(got, ["you", "orchestrator", "agent"]);
    }

    #[test]
    fn each_producer_stores_who_sent_the_event() {
        let meta = tempfile::tempdir().unwrap();
        for notice in [Notice::Ci, Notice::Proposal, Notice::Message(Sender::Agent)] {
            assert!(push(meta.path(), "w1", notice, "b", &SystemPace).is_some());
        }
        assert!(push_typed(meta.path(), "w1", "b", &SystemPace).is_some());

        let got: Vec<_> = read(meta.path(), "w1")
            .into_iter()
            .filter_map(|event| event.sender)
            .collect();

        assert_eq!(got, ["watch", "you", "agent", "you"]);
    }
}
