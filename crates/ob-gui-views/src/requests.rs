//! The requests pane: what waits on the user, and the two-step approval that is the only way to decide one.
//!
//! Requests are user-only. [`Inbox::confirm`] refuses under an agent, and a decision needs three separate acts: pick a
//! request (the whole of it is shown), pick approve or deny, confirm. A request that changed since it was shown
//! (another digest, no longer waiting, expired) is refused, so the user never approves what they did not read. The
//! decision itself is the `overbridge request approve|deny` command, returned as a [`Command`] for the shell to run;
//! this module runs nothing. The agent's own text (`why`, the command) is shown with control characters escaped.

use ob_proto::gui::{RequestRow, RequestStatus, Requests};

use crate::key::is_hidden;

/// The short form of an id shown in a list.
const SHORT_ID: usize = 8;

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestLine<'model> {
    /// The request.
    pub request: &'model RequestRow,
    /// The first characters of its id.
    pub short_id: &'model str,
    /// The command, shell-quoted and escaped, on one line.
    pub command: String,
    /// Whether the user can still decide it.
    pub actionable: bool,
}

/// Everything the user reads before deciding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    /// The command, shell-quoted and escaped.
    pub command: String,
    /// The folder it would run in, escaped.
    pub cwd: String,
    /// The agent's reason, escaped. Never trusted.
    pub why: String,
    /// What made the request tainted, escaped; empty when it is not.
    pub taint: Vec<String>,
}

/// What the user decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Run it; `workspace` also lets the workspace run what it asks later without asking.
    Approve {
        /// Whether the approval covers the workspace.
        workspace: bool,
    },
    /// Refuse it.
    Deny,
}

/// Why a decision did not go through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// An agent runs this process: requests are for the user.
    UnderAgent,
    /// Nothing was picked, or the choice was not made, before confirming.
    NotAsked,
    /// The request is gone, was decided, or changed since it was shown.
    Stale,
    /// Its time ran out.
    Expired,
}

/// The `overbridge` arguments that carry out a decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command(pub Vec<String>);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Step {
    #[default]
    Idle,
    Reviewing {
        id: String,
        digest: String,
    },
    Confirming {
        id: String,
        digest: String,
        choice: Choice,
    },
}

/// The approval state of the pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inbox {
    step: Step,
}

/// `text` with control characters, line separators and invisible direction or format characters written as
/// escapes, so it cannot move the cursor, fake a line or reorder what the user reads.
fn escaped(text: &str) -> String {
    text.chars()
        .flat_map(|ch| {
            if is_hidden(ch) {
                ch.escape_default().collect::<Vec<_>>()
            } else {
                vec![ch]
            }
        })
        .collect()
}

fn word(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "-_./:=@%+,".contains(ch));
    if plain {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

fn command_text(row: &RequestRow) -> String {
    escaped(
        &row.argv
            .iter()
            .map(|arg| word(arg))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

const fn waits(row: &RequestRow) -> bool {
    matches!(row.status, RequestStatus::Pending | RequestStatus::Manual)
}

/// The list, in the server's order (oldest first).
#[must_use]
pub fn lines(model: &Requests) -> Vec<RequestLine<'_>> {
    model
        .rows
        .iter()
        .map(|request| RequestLine {
            request,
            short_id: request.id.get(..SHORT_ID).unwrap_or(&request.id),
            command: command_text(request),
            actionable: waits(request),
        })
        .collect()
}

/// What to show before the user decides `row`.
#[must_use]
pub fn detail(row: &RequestRow) -> Detail {
    Detail {
        command: command_text(row),
        cwd: escaped(&row.cwd),
        why: escaped(&row.why),
        taint: row.taint.iter().map(|text| escaped(text)).collect(),
    }
}

impl Inbox {
    /// Shows `row` in full. A request that no longer waits is not offered.
    pub fn review(&mut self, row: &RequestRow) {
        self.step = if waits(row) {
            Step::Reviewing {
                id: row.id.clone(),
                digest: row.digest.clone(),
            }
        } else {
            Step::Idle
        };
    }

    /// Takes the choice for the request being reviewed; ignored when none is.
    pub fn choose(&mut self, choice: Choice) {
        if let Step::Reviewing { id, digest } = &self.step {
            self.step = Step::Confirming {
                id: id.clone(),
                digest: digest.clone(),
                choice,
            };
        }
    }

    /// Drops what was picked.
    pub fn cancel(&mut self) {
        self.step = Step::Idle;
    }

    /// The choice waiting for the user's confirmation, to word the prompt.
    #[must_use]
    pub const fn pending(&self) -> Option<Choice> {
        match &self.step {
            Step::Confirming { choice, .. } => Some(*choice),
            Step::Idle | Step::Reviewing { .. } => None,
        }
    }

    /// The user confirmed. `model` is the list as it is now, `now_ms` the clock, `under_agent` whether an agent
    /// runs this process. On success the state resets and the command is the one to run.
    ///
    /// # Errors
    /// [`Refusal`] says why nothing may run; the state resets except for `UnderAgent` and `NotAsked`.
    pub fn confirm(
        &mut self,
        model: &Requests,
        now_ms: u64,
        under_agent: bool,
    ) -> Result<Command, Refusal> {
        if under_agent {
            return Err(Refusal::UnderAgent);
        }
        let Step::Confirming { id, digest, choice } = self.step.clone() else {
            return Err(Refusal::NotAsked);
        };
        self.step = Step::Idle;
        let row = model
            .rows
            .iter()
            .find(|row| row.id == id && row.digest == digest && waits(row))
            .ok_or(Refusal::Stale)?;
        if row.status == RequestStatus::Pending && now_ms >= row.expires_at {
            return Err(Refusal::Expired);
        }

        let mut args = vec!["request".to_owned()];
        match choice {
            Choice::Approve { workspace } => {
                args.extend(["approve".to_owned(), id]);
                if workspace {
                    args.push("--workspace".to_owned());
                }
            }
            Choice::Deny => args.extend(["deny".to_owned(), id]),
        }

        Ok(Command(args))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn row(id: &str, digest: &str) -> RequestRow {
        RequestRow {
            id: id.to_owned(),
            ws: "ws1".to_owned(),
            argv: vec!["rm".to_owned(), "-rf".to_owned(), "my dir".to_owned()],
            cwd: "/work".to_owned(),
            why: "clean up\u{1b}[2J".to_owned(),
            tainted: false,
            taint: Vec::new(),
            created_at: 0,
            expires_at: 1000,
            status: RequestStatus::Pending,
            digest: digest.to_owned(),
            kind: None,
        }
    }

    fn model(rows: Vec<RequestRow>) -> Requests {
        Requests { rows }
    }

    fn approve(inbox: &mut Inbox, row: &RequestRow) {
        inbox.review(row);
        inbox.choose(Choice::Approve { workspace: false });
    }

    #[test]
    fn the_agents_text_is_quoted_and_its_control_characters_escaped() {
        let shown = detail(&row("abc", "d1"));

        assert_eq!(shown.command, "rm -rf 'my dir'");
        assert_eq!(shown.why, "clean up\\u{1b}[2J");
    }

    #[test]
    fn a_decision_needs_pick_choice_and_confirm_in_that_order() {
        let pending = row("abcdef123456", "d1");
        let all = model(vec![pending.clone()]);
        let mut inbox = Inbox::default();

        assert_eq!(inbox.confirm(&all, 5, false), Err(Refusal::NotAsked));
        inbox.review(&pending);
        assert_eq!(inbox.confirm(&all, 5, false), Err(Refusal::NotAsked));
        inbox.choose(Choice::Approve { workspace: true });
        assert_eq!(inbox.pending(), Some(Choice::Approve { workspace: true }));
        assert_eq!(
            inbox.confirm(&all, 5, false),
            Ok(Command(vec![
                "request".to_owned(),
                "approve".to_owned(),
                "abcdef123456".to_owned(),
                "--workspace".to_owned()
            ]))
        );
        assert_eq!(inbox.pending(), None);
    }

    #[test]
    fn deny_builds_its_command() {
        let pending = row("abc", "d1");
        let mut inbox = Inbox::default();
        inbox.review(&pending);
        inbox.choose(Choice::Deny);

        assert_eq!(
            inbox.confirm(&model(vec![pending]), 5, false),
            Ok(Command(vec![
                "request".to_owned(),
                "deny".to_owned(),
                "abc".to_owned()
            ]))
        );
    }

    #[test]
    fn an_agent_never_decides_and_keeps_nothing_it_could_replay() {
        let pending = row("abc", "d1");
        let all = model(vec![pending.clone()]);
        let mut inbox = Inbox::default();
        approve(&mut inbox, &pending);

        assert_eq!(inbox.confirm(&all, 5, true), Err(Refusal::UnderAgent));
    }

    #[test]
    fn a_request_changed_since_it_was_shown_is_refused_and_the_pick_is_dropped() {
        let shown = row("abc", "d1");
        let mut inbox = Inbox::default();
        approve(&mut inbox, &shown);

        assert_eq!(
            inbox.confirm(&model(vec![row("abc", "d2")]), 5, false),
            Err(Refusal::Stale)
        );
        assert_eq!(
            inbox.confirm(&model(vec![shown.clone()]), 5, false),
            Err(Refusal::NotAsked)
        );

        let mut decided = shown.clone();
        decided.status = RequestStatus::Done;
        approve(&mut inbox, &shown);
        assert_eq!(
            inbox.confirm(&model(vec![decided]), 5, false),
            Err(Refusal::Stale)
        );
        approve(&mut inbox, &shown);
        assert_eq!(inbox.confirm(&model(vec![]), 5, false), Err(Refusal::Stale));
    }

    #[test]
    fn a_request_past_its_time_is_refused_and_one_that_is_not_waiting_is_not_offered() {
        let shown = row("abc", "d1");
        let mut inbox = Inbox::default();
        approve(&mut inbox, &shown);
        assert_eq!(
            inbox.confirm(&model(vec![shown.clone()]), 1000, false),
            Err(Refusal::Expired)
        );

        let mut done = shown;
        done.status = RequestStatus::Denied;
        inbox.review(&done);
        inbox.choose(Choice::Deny);
        assert_eq!(inbox.pending(), None);
    }

    #[test]
    fn direction_marks_in_the_agents_text_are_escaped() {
        let mut sneaky = row("abc", "d1");
        sneaky.why = "safe\u{202e}dne".to_owned();
        sneaky.argv = vec!["ls".to_owned(), "a\u{200b}b".to_owned()];

        let shown = detail(&sneaky);

        assert_eq!(shown.why, "safe\\u{202e}dne");
        assert_eq!(shown.command, "ls 'a\\u{200b}b'");
    }

    #[test]
    fn a_manual_request_does_not_expire() {
        let mut manual = row("abc", "d1");
        manual.status = RequestStatus::Manual;
        let mut inbox = Inbox::default();
        approve(&mut inbox, &manual);

        assert_eq!(
            inbox
                .confirm(&model(vec![manual]), 5000, false)
                .map(|command| command.0[1].clone()),
            Ok("approve".to_owned())
        );
    }

    #[test]
    fn the_list_marks_what_can_still_be_decided() {
        let mut done = row("zzzzzzzzzzzz", "d");
        done.status = RequestStatus::Done;
        let all = model(vec![row("abcdef123456", "d1"), done]);

        let got: Vec<(&str, bool)> = lines(&all)
            .iter()
            .map(|line| (line.short_id, line.actionable))
            .collect();

        assert_eq!(got, [("abcdef12", true), ("zzzzzzzz", false)]);
    }
}
