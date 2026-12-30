//! Pure, so tested without a window.

use ob_gui_api::control_ids::{
    CARD_EDITOR, CARD_ICEBOX, CARD_OPEN_PR, CARD_REMOVE, CARD_RESTART, CARD_SILENCE, CARD_THAW,
    ControlId,
};
use ob_gui_api::{Action, Card};
use ob_state::Group;

use crate::actions::DOWN;
use crate::status_bar::Server;
/// Shows the key the list binds to `action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Choice<What = Action> {
    pub(crate) label: &'static str,
    pub(crate) control: ControlId,
    pub(crate) action: What,
    /// Why it cannot be chosen.
    pub(crate) reason: Option<&'static str>,
}

const RESTART: &str = "Restart the agent";

/// From the first claim that has one.
pub(crate) fn pull_request(card: &Card) -> Option<(&str, u64)> {
    card.claims
        .iter()
        .find_map(|claim| claim.pr.map(|number| (claim.repo.as_str(), number)))
}

/// What a card with no tab is called: one that resumes by itself is paused.
pub(crate) fn held_word(card: &Card) -> &'static str {
    match card.group.as_deref().and_then(Group::from_key) {
        Some(Group::Paused) => "paused",
        Some(Group::LocalReview) => "in local review",
        _ => "iceboxed",
    }
}

/// A review workspace's "Silence review" entry, with why it cannot be chosen. A silenced review is removed.
pub(crate) fn silence(card: &Card, listed: bool, server: Server) -> Option<Choice<()>> {
    card.review.then(|| Choice {
        label: "Silence review",
        control: CARD_SILENCE,
        action: (),
        reason: (server == Server::Disconnected)
            .then_some(DOWN)
            .or_else(|| (!listed).then_some("not in PR lists")),
    })
}

/// The entries of `card`, the destructive one last. `listed` is whether the address of its pull request is known.
pub(crate) fn choices(card: &Card, listed: bool, server: Server) -> [Choice; 6] {
    let of = |label, control, action, reason| Choice {
        label,
        control,
        action,
        reason,
    };
    let no_address = match (pull_request(card), listed) {
        (None, _) => Some("no PR"),
        (Some(_), false) => Some("not in PR lists"),
        (Some(_), true) => None,
    };
    let offline = (server == Server::Disconnected).then_some(DOWN);
    let frozen = offline.or_else(|| card.iceboxed.then(|| held_word(card)));
    let thawed = offline.or_else(|| (!card.iceboxed).then_some("not held"));

    [
        of("Open in editor", CARD_EDITOR, Action::Edit, None),
        of("Open PR", CARD_OPEN_PR, Action::Open, no_address),
        of(RESTART, CARD_RESTART, Action::Restart, frozen),
        of("Icebox", CARD_ICEBOX, Action::Freeze, frozen),
        of("Thaw", CARD_THAW, Action::Freeze, thawed),
        of("Remove workspace…", CARD_REMOVE, Action::Dismiss, offline),
    ]
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{Activity, Card, Claim, Face};
    use pretty_assertions::assert_eq;

    use super::{choices, silence};
    use crate::status_bar::Server;

    fn card(pr: Option<u64>, iceboxed: bool) -> Card {
        Card {
            ws: "w1".to_owned(),
            activity: Activity::Idle,
            claims: vec![Claim {
                repo: "app".to_owned(),
                branch: None,
                pr,
                ci: None,
                failing: Vec::new(),
                jobs: None,
                stack: Vec::new(),
                job_list: Vec::new(),
            }],
            iceboxed,
            blocked: false,
            review: false,
            group: None,
            waiting_since: None,
            face: Face::default(),
            block: None,
            tasks: None,
            since: None,
            background: false,
        }
    }

    #[test]
    fn only_a_listed_review_on_a_live_server_can_be_silenced() {
        let review = Card {
            review: true,
            ..card(Some(7), false)
        };
        let reason =
            |card: &Card, listed, server| silence(card, listed, server).map(|it| it.reason);

        assert_eq!(reason(&card(Some(7), false), true, Server::Connected), None);
        assert_eq!(reason(&review, true, Server::Connected), Some(None));
        assert_eq!(
            reason(&review, false, Server::Connected),
            Some(Some("not in PR lists"))
        );
        assert_eq!(
            reason(&review, true, Server::Disconnected),
            Some(Some("server disconnected"))
        );
    }

    #[test]
    fn a_down_server_refuses_every_entry_that_needs_it() {
        assert_eq!(
            choices(&card(Some(7), false), true, Server::Disconnected).map(|choice| choice.reason),
            [
                None,
                None,
                Some("server disconnected"),
                Some("server disconnected"),
                Some("server disconnected"),
                Some("server disconnected"),
            ]
        );
    }

    #[test]
    fn an_entry_that_cannot_act_says_why() {
        let cases = [
            (
                card(Some(7), false),
                true,
                [None, None, None, None, Some("not held"), None],
            ),
            (
                card(Some(7), false),
                false,
                [
                    None,
                    Some("not in PR lists"),
                    None,
                    None,
                    Some("not held"),
                    None,
                ],
            ),
            (
                card(None, true),
                false,
                [
                    None,
                    Some("no PR"),
                    Some("iceboxed"),
                    Some("iceboxed"),
                    None,
                    None,
                ],
            ),
        ];

        for (card, listed, expect) in cases {
            assert_eq!(
                choices(&card, listed, Server::Connected).map(|choice| choice.reason),
                expect
            );
        }
    }
}
