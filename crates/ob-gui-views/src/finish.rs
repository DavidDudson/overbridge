use ob_gui_api::Token;
use ob_proto::gui::{EnvStatus, HeldReview};

use crate::call::{ActionCall, review_dismiss_call, review_send_call};
use crate::held::clean;
use crate::lines::ViewLine;

/// How a review is finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishAs {
    Comment,
    Approve,
    RequestChanges,
    Dismiss,
}

const CHOICES: [(&str, FinishAs, &str); 4] = [
    ("c", FinishAs::Comment, "Comment"),
    ("a", FinishAs::Approve, "Approve"),
    ("r", FinishAs::RequestChanges, "Request changes"),
    ("d", FinishAs::Dismiss, "Dismiss"),
];

impl FinishAs {
    pub const ALL: [Self; 4] = [
        Self::Comment,
        Self::Approve,
        Self::RequestChanges,
        Self::Dismiss,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Comment => "Comment",
            Self::Approve => "Approve",
            Self::RequestChanges => "Request changes",
            Self::Dismiss => "Dismiss",
        }
    }

    /// What submitting it does, said before it is done.
    #[must_use]
    pub const fn effect(self) -> &'static str {
        match self {
            Self::Dismiss => "removes the review workspace",
            Self::Comment | Self::Approve | Self::RequestChanges => "sends it to GitHub as you",
        }
    }

    const fn event(self) -> Option<&'static str> {
        match self {
            Self::Comment => Some("comment"),
            Self::Approve => Some("approve"),
            Self::RequestChanges => Some("request-changes"),
            Self::Dismiss => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sending {
    Review,
    Dismiss,
}

type Basis = (Option<String>, bool, Option<bool>);

fn basis(review: &HeldReview) -> Basis {
    (held_at(review), sent_already(review), review.new_commits)
}

#[derive(Debug, Default)]
pub(crate) struct Finish {
    chosen: Option<(FinishAs, Option<String>)>,
    force: Option<Basis>,
    sending: Option<Sending>,
    spent: bool,
    refused_without_force: bool,
    outcome: Option<Result<String, String>>,
}

fn held_at(review: &HeldReview) -> Option<String> {
    review.held.as_ref().map(|held| held.at.clone())
}

const fn sent_already(review: &HeldReview) -> bool {
    matches!(review.status, EnvStatus::Posted | EnvStatus::Approved)
}

impl Finish {
    fn needs_force(&self, review: &HeldReview) -> bool {
        self.refused_without_force || review.new_commits == Some(true) || sent_already(review)
    }

    pub(crate) const fn sending(&self) -> Option<Sending> {
        self.sending
    }

    fn forced(&self, review: &HeldReview) -> bool {
        self.needs_force(review) && self.force.as_ref() == Some(&basis(review))
    }

    pub(crate) const fn waiting(sending: Sending) -> Self {
        Self {
            chosen: None,
            force: None,
            sending: Some(sending),
            spent: false,
            refused_without_force: false,
            outcome: None,
        }
    }

    /// What Enter would do with the way picked.
    pub(crate) fn hint(&self, review: &HeldReview) -> Option<ViewLine> {
        let Some(chosen) = self.current(review) else {
            let idle = self.sending.is_none() && self.outcome.is_none();
            return idle.then(|| {
                ViewLine::plain(
                    "Finishing the review: no verdict picked yet",
                    Token::InkBright,
                )
            });
        };
        let out = match chosen {
            FinishAs::Approve => ", leaving the findings out",
            FinishAs::Comment | FinishAs::RequestChanges | FinishAs::Dismiss => "",
        };

        Some(ViewLine::plain(
            format!("{}: {}{out}", chosen.label(), chosen.effect()),
            Token::InkBright,
        ))
    }

    pub(crate) fn current(&self, review: &HeldReview) -> Option<FinishAs> {
        self.chosen
            .as_ref()
            .filter(|(choice, at)| *choice == FinishAs::Dismiss || *at == held_at(review))
            .map(|(choice, _)| *choice)
    }

    pub(crate) fn key(
        &mut self,
        name: &str,
        review: &HeldReview,
        call: &mut Option<ActionCall>,
    ) -> bool {
        if self.sending.is_some() {
            return true;
        }
        match name {
            "escape" => return false,
            "f" if self.needs_force(review) => self.toggle_force(review),
            "enter" => *call = self.confirm(review),
            _ => {
                if let Some((_, choice, _)) = CHOICES.iter().find(|(key, ..)| *key == name)
                    && !self.spent
                    && (choice.event().is_none() || review.held.is_some())
                {
                    self.chosen = Some((*choice, held_at(review)));
                }
            }
        }

        true
    }

    /// Whether submitting `choice` now would post anything.
    pub(crate) fn takes(&self, choice: FinishAs, review: &HeldReview) -> bool {
        let free = self.sending.is_none();
        match choice.event() {
            None => free,
            Some(_) => {
                free && !self.spent
                    && review.held.is_some()
                    && (!self.needs_force(review) || self.forced(review))
            }
        }
    }

    /// The call that submits `verdict` on the review as it is now.
    pub(crate) fn call(&self, verdict: FinishAs, review: &HeldReview) -> Option<ActionCall> {
        if !self.takes(verdict, review) {
            return None;
        }
        match (verdict.event(), &review.held) {
            (None, _) => Some(review_dismiss_call(&review.ws)),
            (Some(event), Some(held)) => Some(review_send_call(
                &review.ws,
                event,
                &held.at,
                self.forced(review),
                review.drafts_rev,
            )),
            (Some(_), None) => None,
        }
    }

    /// Marks a send as under way.
    pub(crate) fn sent(&mut self, verdict: FinishAs) {
        self.chosen = None;
        self.sending = Some(if verdict == FinishAs::Dismiss {
            Sending::Dismiss
        } else {
            Sending::Review
        });
        self.outcome = None;
    }

    /// The state of "Send anyway", where a send needs it.
    pub(crate) fn force(&self, review: &HeldReview) -> Option<bool> {
        self.needs_force(review).then(|| self.forced(review))
    }

    pub(crate) fn toggle_force(&mut self, review: &HeldReview) {
        if self.needs_force(review) && self.sending.is_none() {
            self.force = (!self.forced(review)).then(|| basis(review));
        }
    }

    fn confirm(&mut self, review: &HeldReview) -> Option<ActionCall> {
        let verdict = self.current(review)?;
        let call = self.call(verdict, review)?;
        self.sent(verdict);

        Some(call)
    }

    /// Lets go of a failed send; true when there was one to let go of.
    pub(crate) fn reread(&mut self) -> bool {
        std::mem::take(&mut self.spent)
    }

    pub(crate) fn posted(&mut self, result: &Result<String, String>) {
        if let Some(sending) = self.sending.take() {
            let dismissing = sending == Sending::Dismiss;
            let outcome = match result {
                Ok(said)
                    if dismissing && !said.lines().any(|line| line.starts_with("dismissed ")) =>
                {
                    Err(said.clone())
                }
                other => other.clone(),
            };
            self.refused_without_force = outcome
                .as_ref()
                .is_err_and(|why| why.contains("pass --force"));
            self.spent = !dismissing && outcome.is_err() && !self.refused_without_force;
            self.force = None;
            self.outcome = Some(outcome);
        }
    }

    /// Why the review may not be sent as it is, and what the last send said.
    pub(crate) fn status(&self, review: &HeldReview) -> Vec<ViewLine> {
        let mut lines = Vec::new();
        warnings(review, &mut lines);
        self.outcome_lines(&mut lines);

        lines
    }

    fn outcome_lines(&self, lines: &mut Vec<ViewLine>) {
        match &self.outcome {
            Some(Ok(said)) => lines.push(ViewLine::plain(clean(said), Token::StatusDone)),
            Some(Err(why)) => {
                lines.push(ViewLine::plain(
                    format!("! {}", clean(why)),
                    Token::StatusFailed,
                ));
            }
            None => {}
        }
        let hint = if self.sending.is_some() {
            Some("sending\u{2026}")
        } else {
            self.spent.then_some("Check the PR, then try again")
        };
        lines.extend(hint.map(|hint| ViewLine::plain(hint, Token::InkMuted)));
    }
}

fn warnings(review: &HeldReview, lines: &mut Vec<ViewLine>) {
    if sent_already(review) {
        lines.push(ViewLine::plain(
            "This review was already sent",
            Token::StatusAttention,
        ));
    }
    if review.new_commits == Some(true) {
        lines.push(ViewLine::plain(
            "New commits since the agent read it",
            Token::StatusAttention,
        ));
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;

    const HELD: &str = include_str!("../../../proto/fixtures/gui/gui-held.full.json");
    const WS: &str = "app-review-7";
    const AT: &str = "2026-01-04T00:00:00.000Z";
    const REV: Option<u64> = Some(4);

    fn review(status: &str, moved: bool) -> HeldReview {
        let mut body: Value = serde_json::from_str(HELD).expect("fixture");
        body["status"] = json!(status);
        body["newCommits"] = json!(moved);
        body["ws"] = json!(WS);
        serde_json::from_value(body).expect("review")
    }

    fn press(finish: &mut Finish, review: &HeldReview, keys: &[&str]) -> Option<ActionCall> {
        let mut call = None;
        for name in keys {
            finish.key(name, review, &mut call);
        }
        call
    }

    #[rstest]
    #[case::comment("ready", false, &["c", "enter"], Some(review_send_call(WS, "comment", AT, false, REV)))]
    #[case::approve("ready", false, &["a", "enter"], Some(review_send_call(WS, "approve", AT, false, REV)))]
    #[case::changes("ready", false, &["r", "enter"], Some(review_send_call(WS, "request-changes", AT, false, REV)))]
    #[case::dismiss("ready", true, &["d", "enter"], Some(review_dismiss_call(WS)))]
    #[case::unconfirmed("ready", false, &["c"], None)]
    #[case::nothing_chosen("ready", false, &["enter"], None)]
    #[case::moved_head("ready", true, &["c", "enter"], None)]
    #[case::moved_head_forced("ready", true, &["c", "f", "enter"], Some(review_send_call(WS, "comment", AT, true, REV)))]
    #[case::already_sent("posted", false, &["c", "enter"], None)]
    fn only_a_confirmed_choice_is_sent(
        #[case] status: &str,
        #[case] moved: bool,
        #[case] keys: &[&str],
        #[case] want: Option<ActionCall>,
    ) {
        assert_eq!(
            press(&mut Finish::default(), &review(status, moved), keys),
            want
        );
    }

    #[rstest]
    #[case::may_have_been_sent("the review may not have been sent", &["c", "enter"], None)]
    #[case::refused_before_sending("new commits, or pass --force", &["c", "f", "enter"], Some(review_send_call(WS, "comment", AT, true, REV)))]
    fn a_failure_resends_only_when_nothing_left(
        #[case] why: &str,
        #[case] keys: &[&str],
        #[case] want: Option<ActionCall>,
    ) {
        let review = review("ready", false);
        let mut finish = Finish::default();
        press(&mut finish, &review, &["c", "enter"]);
        finish.posted(&Err(why.to_owned()));

        assert_eq!(press(&mut finish, &review, keys), want);
    }

    #[test]
    fn a_choice_made_before_a_refresh_is_not_sent() {
        let mut review = review("ready", false);
        let mut finish = Finish::default();
        press(&mut finish, &review, &["c"]);
        review.held.as_mut().expect("held").at = "later".to_owned();

        assert_eq!(press(&mut finish, &review, &["enter"]), None);
    }

    #[test]
    fn a_force_ticked_before_a_new_hold_is_not_sent() {
        let mut review = review("ready", true);
        let mut finish = Finish::default();
        press(&mut finish, &review, &["c", "f"]);
        review.held.as_mut().expect("held").at = "later".to_owned();

        assert_eq!(press(&mut finish, &review, &["c", "enter"]), None);
    }

    #[test]
    fn a_refused_dismiss_is_a_failure_that_can_be_tried_again() {
        let review = review("ready", false);
        let mut finish = Finish::default();
        press(&mut finish, &review, &["d", "enter"]);
        finish.posted(&Ok("app-review-7 has unsaved work".to_owned()));

        assert!(
            finish
                .status(&review)
                .iter()
                .any(|line| line.text() == "! app-review-7 has unsaved work")
        );
        assert_eq!(
            press(&mut finish, &review, &["d", "enter"]),
            Some(review_dismiss_call(WS))
        );
    }
}
