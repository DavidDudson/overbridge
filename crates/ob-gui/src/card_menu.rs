//! Pure, so tested without a window.

use ob_gui_api::{Action, Card};

/// Shows the key the list binds to `action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) label: &'static str,
    pub(crate) action: Action,
    /// Why it cannot be chosen.
    pub(crate) reason: Option<&'static str>,
}

const RESTART: &str = "Restart the agent";

pub(crate) fn more(card: &Card) -> [Choice; 1] {
    [Choice {
        label: RESTART,
        action: Action::Restart,
        reason: card.iceboxed.then_some("frozen"),
    }]
}
/// From the first claim that has one.
pub(crate) fn pull_request(card: &Card) -> Option<(&str, u64)> {
    card.claims
        .iter()
        .find_map(|claim| claim.pr.map(|number| (claim.repo.as_str(), number)))
}

/// The destructive entry is last. `listed`: whether the pull request's address is known.
pub(crate) fn choices(card: &Card, listed: bool) -> [Choice; 6] {
    let of = |label, action, reason| Choice {
        label,
        action,
        reason,
    };
    let no_address = match (pull_request(card), listed) {
        (None, _) => Some("no pull request"),
        (Some(_), false) => Some("not in your PR lists"),
        (Some(_), true) => None,
    };
    let frozen = card.iceboxed.then_some("frozen");
    let thawed = (!card.iceboxed).then_some("not frozen");

    [
        of("Open in editor", Action::Edit, None),
        of("Open pull request", Action::Open, no_address),
        of(RESTART, Action::Restart, frozen),
        of("Freeze", Action::Freeze, frozen),
        of("Thaw", Action::Freeze, thawed),
        of("Remove workspace…", Action::Dismiss, None),
    ]
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{Action, Activity, Card, Claim, Face};
    use pretty_assertions::assert_eq;

    use super::{choices, more};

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
            }],
            iceboxed,
            blocked: false,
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
    fn the_more_menu_restarts_any_workspace_but_a_frozen_one() {
        for (iceboxed, reason) in [(false, None), (true, Some("frozen"))] {
            let entries = more(&card(None, iceboxed))
                .map(|choice| (choice.label, choice.action, choice.reason));

            assert_eq!(entries, [("Restart the agent", Action::Restart, reason)]);
        }
    }

    #[test]
    fn an_entry_that_cannot_act_says_why() {
        let cases = [
            (
                card(Some(7), false),
                true,
                [None, None, None, None, Some("not frozen"), None],
            ),
            (
                card(Some(7), false),
                false,
                [
                    None,
                    Some("not in your PR lists"),
                    None,
                    None,
                    Some("not frozen"),
                    None,
                ],
            ),
            (
                card(None, true),
                false,
                [
                    None,
                    Some("no pull request"),
                    Some("frozen"),
                    Some("frozen"),
                    None,
                    None,
                ],
            ),
        ];

        for (card, listed, expect) in cases {
            assert_eq!(choices(&card, listed).map(|choice| choice.reason), expect);
        }
    }
}
