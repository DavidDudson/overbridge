use std::collections::BTreeSet;

use ob_gui_api::Token;
use ob_proto::gui::{
    ReviewerState, WorkChecks, WorkPr, WorkPrState, WorkReviewer, WorkRow, WorkStatus,
};

use crate::lines::Span;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Who<'a> {
    pub viewers: &'a [String],
    pub needs_you: &'a BTreeSet<String>,
}

impl Who<'_> {
    pub(crate) fn needs_you(self, work: &WorkRow) -> bool {
        self.needs_you.contains(&work.url)
            || (!work.id.bytes().all(|byte| byte.is_ascii_digit())
                && self.needs_you.contains(&work.id))
    }

    pub(crate) fn mine(self, work: &WorkRow) -> bool {
        work.owner
            .as_ref()
            .is_some_and(|owner| is_viewer(self.viewers, owner))
            || reviewers(work).any(|reviewer| is_viewer(self.viewers, &reviewer.login))
    }
}

pub(crate) fn is_viewer(viewers: &[String], name: &str) -> bool {
    viewers.iter().any(|viewer| viewer == name)
}

fn reviewers(work: &WorkRow) -> impl Iterator<Item = &WorkReviewer> {
    work.pr.iter().flat_map(|pr| &pr.reviewers)
}

fn open_pr(work: &WorkRow) -> Option<&WorkPr> {
    work.pr
        .as_ref()
        .filter(|pr| !matches!(pr.state, WorkPrState::Merged))
}

pub(crate) fn needs_reapproval(work: &WorkRow) -> bool {
    open_pr(work).is_some_and(|pr| {
        pr.reviewers
            .iter()
            .any(|reviewer| reviewer.state == ReviewerState::Reapprove)
    })
}

pub(crate) fn unresolved(work: &WorkRow) -> usize {
    open_pr(work).map_or(0, |pr| pr.unresolved.len())
}

pub(crate) const fn unowned(work: &WorkRow) -> bool {
    work.owner.is_none() && !matches!(work.status, WorkStatus::Done)
}

pub(crate) fn name_of<'a>(viewers: &[String], name: &'a str) -> &'a str {
    if is_viewer(viewers, name) {
        "You"
    } else {
        name
    }
}

pub(crate) fn owner_span(work: &WorkRow) -> Span {
    work.owner.as_ref().map_or_else(
        || Span::new("No one", Token::InkMuted),
        |owner| Span::new(owner.as_str(), Token::Ink),
    )
}

pub(crate) const fn pr_state(pr: &WorkPr) -> (&'static str, Token) {
    match (&pr.state, &pr.checks) {
        (WorkPrState::Merged, _) => ("merged", Token::InkMuted),
        _ if pr.conflict => ("conflict", Token::StatusAttention),
        (_, Some(WorkChecks::Failure)) => ("checks failed", Token::StatusFailed),
        (WorkPrState::Draft, _) => ("draft", Token::InkMuted),
        (_, Some(WorkChecks::Success)) => ("checks passed", Token::StatusDone),
        (_, Some(WorkChecks::Pending)) => ("checks running", Token::StatusRunning),
        _ => ("open", Token::Ink),
    }
}

pub(crate) fn pr_span(work: &WorkRow) -> Span {
    work.pr.as_ref().map_or_else(
        || Span::new("", Token::InkMuted),
        |pr| {
            let (label, token) = pr_state(pr);

            Span::new(format!("#{}, {label}", pr.number), token)
        },
    )
}

pub(crate) const fn review_word(state: ReviewerState) -> (&'static str, Token) {
    match state {
        ReviewerState::Reapprove => ("re-approve", Token::StatusAttention),
        ReviewerState::Changes => ("changes", Token::StatusAttention),
        ReviewerState::Requested => ("asked", Token::Ink),
        ReviewerState::Approved => ("approved", Token::StatusDone),
        ReviewerState::Commented => ("commented", Token::InkMuted),
        ReviewerState::Unknown => ("unknown", Token::InkMuted),
    }
}

const fn urgency(state: ReviewerState) -> u8 {
    match state {
        ReviewerState::Reapprove => 0,
        ReviewerState::Changes => 1,
        ReviewerState::Requested => 2,
        ReviewerState::Approved => 3,
        ReviewerState::Commented => 4,
        ReviewerState::Unknown => 5,
    }
}

pub(crate) fn lead_reviewer<'a>(work: &'a WorkRow, viewers: &[String]) -> Option<&'a WorkReviewer> {
    reviewers(work).min_by_key(|reviewer| {
        (
            urgency(reviewer.state),
            !is_viewer(viewers, &reviewer.login),
        )
    })
}

pub(crate) fn reviewer_span(work: &WorkRow, viewers: &[String]) -> Span {
    let open = unresolved(work);
    let Some(lead) = lead_reviewer(work, viewers) else {
        let text = if open > 0 {
            format!("{open} open")
        } else {
            String::new()
        };

        return Span::new(text, Token::InkMuted);
    };
    let (label, token) = review_word(lead.state);
    let mut text = format!("{}, {label}", name_of(viewers, &lead.login));
    let others = reviewers(work).count().saturating_sub(1);
    if others > 0 {
        text = format!("{text} +{others}");
    }
    if open > 0 {
        text = format!("{text} · {open} open");
    }

    Span::new(text, token)
}

pub(crate) fn frees_total(work: &WorkRow) -> usize {
    work.frees.map_or(0, |frees| frees.total)
}

pub(crate) fn frees_span(work: &WorkRow) -> Span {
    let total = frees_total(work);
    let text = if total == 0 {
        String::new()
    } else {
        total.to_string()
    };

    Span::new(text, Token::Ink)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn work(extra: &serde_json::Value) -> WorkRow {
        let mut row = serde_json::json!({
            "repo": "app", "id": "1", "title": "t", "url": "u", "status": "todo",
            "labels": [], "blockedBy": [], "updatedAt": "",
        });
        for (key, value) in extra.as_object().expect("an object") {
            row[key] = value.clone();
        }

        serde_json::from_value(row).expect("a row")
    }

    fn pr(
        state: &str,
        checks: Option<&str>,
        conflict: bool,
        reviewers: &[(&str, &str)],
    ) -> WorkRow {
        let reviewers: Vec<_> = reviewers
            .iter()
            .map(|(login, state)| serde_json::json!({"login": login, "state": state}))
            .collect();

        work(&serde_json::json!({"pr": {
            "number": 7, "url": "", "state": state, "checks": checks, "conflict": conflict,
            "reviewers": reviewers,
            "unresolved": [],
        }}))
    }

    #[rstest]
    #[case::merged("merged", Some("failure"), true, "#7, merged")]
    #[case::conflict("open", Some("success"), true, "#7, conflict")]
    #[case::failing_draft("draft", Some("failure"), false, "#7, checks failed")]
    #[case::draft("draft", Some("success"), false, "#7, draft")]
    #[case::passed("open", Some("success"), false, "#7, checks passed")]
    #[case::running("open", Some("pending"), false, "#7, checks running")]
    #[case::no_checks("open", None, false, "#7, open")]
    fn a_pr_cell_says_the_thing_that_matters_most(
        #[case] state: &str,
        #[case] checks: Option<&str>,
        #[case] conflict: bool,
        #[case] text: &str,
    ) {
        assert_eq!(pr_span(&pr(state, checks, conflict, &[])).text, text);
    }

    #[rstest]
    #[case::none(&[], "")]
    #[case::you(&[("me", "approved")], "You, approved")]
    #[case::most_urgent_leads(&[("ann", "approved"), ("bo", "reapprove")], "bo, re-approve +1")]
    #[case::you_lead_a_tie(&[("ann", "requested"), ("me", "requested")], "You, asked +1")]
    fn a_reviewer_cell_leads_with_who_has_to_act(
        #[case] reviewers: &[(&str, &str)],
        #[case] text: &str,
    ) {
        let row = pr("open", None, false, reviewers);

        assert_eq!(reviewer_span(&row, &["me".to_owned()]).text, text);
    }

    #[rstest]
    #[case::url("https://x/app/12", "12", true)]
    #[case::another_repos_number("12", "12", false)]
    #[case::ticket_key("ENG-12", "ENG-12", true)]
    fn needs_you_matches_the_url_or_a_key_no_other_repo_has(
        #[case] held: &str,
        #[case] id: &str,
        #[case] found: bool,
    ) {
        let needs_you = BTreeSet::from([held.to_owned()]);
        let who = Who {
            viewers: &[],
            needs_you: &needs_you,
        };
        let row = work(&serde_json::json!({"id": id, "url": "https://x/app/12"}));

        assert_eq!(who.needs_you(&row), found);
    }

    #[rstest]
    #[case::open("open", "1 open", 1)]
    #[case::merged("merged", "", 0)]
    fn only_an_open_pr_waits_on_review_threads(
        #[case] state: &str,
        #[case] cell: &str,
        #[case] open: usize,
    ) {
        let row = work(&serde_json::json!({"pr": {
            "number": 7, "url": "", "state": state, "reviewers": [],
            "unresolved": [{"author": "bot", "path": "a.rs", "body": "why"}],
        }}));

        assert_eq!(reviewer_span(&row, &[]).text, cell);
        assert_eq!(unresolved(&row), open);
    }

    #[rstest]
    #[case::owner(serde_json::json!({"owner": "me"}), true)]
    #[case::someone_else(serde_json::json!({"owner": "ann"}), false)]
    #[case::nobody(serde_json::json!({}), false)]
    fn mine_is_what_you_own_or_review(#[case] extra: serde_json::Value, #[case] mine: bool) {
        let viewers = ["me".to_owned()];
        let needs_you = BTreeSet::new();
        let who = Who {
            viewers: &viewers,
            needs_you: &needs_you,
        };

        assert_eq!(who.mine(&work(&extra)), mine);
        assert!(who.mine(&pr("open", None, false, &[("me", "requested")])));
    }
}
