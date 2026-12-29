use std::collections::HashMap;
use std::time::{Duration, Instant};

use ob_action::Action;
use ob_gui_api::{Header, HeaderPr, PrState};
use ob_gui_views::ActionCall;
use serde_json::Value;
use url::Url;

use crate::pr_header::lead;
use crate::status_bar::Server;

pub(crate) const ARM: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) reference: String,
    pub(crate) head: String,
}

impl Target {
    /// The target of a list row's merge call; none when the row named no head commit.
    pub(crate) fn of(call: &ActionCall) -> Option<Self> {
        let text = |key| call.args.get(key)?.as_str().map(str::to_owned);

        text("ref")
            .zip(text("head"))
            .map(|(reference, head)| Self { reference, head })
    }

    pub(crate) fn call(&self) -> ActionCall {
        ActionCall {
            action: Action::PrMerge,
            args: [("ref", &self.reference), ("head", &self.head)]
                .into_iter()
                .map(|(key, value)| (key.to_owned(), Value::from(value.clone())))
                .collect(),
        }
    }
}

fn reference(url: &str) -> Option<String> {
    let page = Url::parse(url).ok()?;
    let mut parts = page.path_segments()?;
    let (owner, repo) = (parts.next()?, parts.next()?);
    let number = (parts.next()? == "pull").then(|| parts.next()).flatten()?;

    Some(format!("{owner}/{repo}#{number}"))
}

pub(crate) fn target(header: &Header) -> Result<Target, &'static str> {
    target_of(lead(header).ok_or("no PR")?)
}

pub(crate) fn target_of(pr: &HeaderPr) -> Result<Target, &'static str> {
    if pr.state != PrState::Mergeable {
        return Err("not mergeable");
    }
    if pr.draft {
        return Err("still a draft");
    }
    if !pr.claimed {
        return Err("not claimed by this workspace");
    }
    if pr.stack.len() > 1 {
        return Err("stacked: merge it with gh stack");
    }

    reference(&pr.url)
        .zip(pr.head.clone())
        .map(|(reference, head)| Target { reference, head })
        .ok_or("the server named no head commit")
}

pub(crate) fn draft_call(header: &Header) -> Result<ActionCall, &'static str> {
    draft_call_of(lead(header).ok_or("no PR")?)
}

pub(crate) fn draft_call_of(pr: &HeaderPr) -> Result<ActionCall, &'static str> {
    if !pr.claimed {
        return Err("not claimed by this workspace");
    }
    if pr.state == PrState::Merged {
        return Err("already merged");
    }
    if pr.state == PrState::Closed {
        return Err("closed");
    }
    let reference = reference(&pr.url).ok_or("no PR")?;
    let action = if pr.draft {
        Action::PrReady
    } else {
        Action::PrDraft
    };
    let args = std::iter::once(("ref", reference))
        .chain(pr.head.clone().map(|head| ("head", head)))
        .map(|(key, value)| (key.to_owned(), Value::from(value)))
        .collect();

    Ok(ActionCall { action, args })
}

pub(crate) const fn refusal(server: Server, under_agent: bool) -> Option<&'static str> {
    match server {
        _ if under_agent => Some("only a person can merge"),
        Server::Disconnected => Some("server disconnected"),
        Server::Connecting | Server::Connected => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Button {
    pub(crate) label: &'static str,
    pub(crate) disabled: bool,
}

/// What one PR of the details panel offers; a refusal is why its button is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RowActions {
    pub(crate) draft_label: &'static str,
    pub(crate) draft_refusal: Option<&'static str>,
    pub(crate) merge_label: &'static str,
    pub(crate) merge_off: bool,
    pub(crate) merge_refusal: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Stage {
    Armed(String, Instant),
    Sent,
    Merged,
}

#[derive(Debug, Default)]
pub(crate) struct Merges(HashMap<String, Stage>);

impl Merges {
    pub(crate) fn press(&mut self, target: Target, now: Instant) -> Option<Target> {
        let confirmed = match self.0.get(&target.reference) {
            Some(Stage::Sent | Stage::Merged) => return None,
            Some(Stage::Armed(head, at)) => *head == target.head && now.duration_since(*at) <= ARM,
            None => false,
        };
        let stage = if confirmed {
            Stage::Sent
        } else {
            Stage::Armed(target.head.clone(), now)
        };
        self.0.insert(target.reference.clone(), stage);

        confirmed.then_some(target)
    }

    /// Whether one more press within [`ARM`] merges.
    pub(crate) fn armed(&self, reference: &str, now: Instant) -> bool {
        matches!(self.0.get(reference), Some(Stage::Armed(_, at)) if now.duration_since(*at) <= ARM)
    }

    pub(crate) fn finished(&mut self, target: &Target, merged: bool) {
        if merged {
            self.0.insert(target.reference.clone(), Stage::Merged);
        } else {
            self.0.remove(&target.reference);
        }
    }

    /// None for a merged or closed PR, which has nothing left to do.
    pub(crate) fn row(
        &self,
        pr: &HeaderPr,
        now: Instant,
        down: Option<&'static str>,
        merge_down: Option<&'static str>,
    ) -> Option<RowActions> {
        if matches!(pr.state, PrState::Merged | PrState::Closed) {
            return None;
        }
        let button = self.button_of(pr, now, merge_down);
        let merge_refusal =
            merge_down.or_else(|| button.map_or_else(|| target_of(pr).err(), |_| None));

        Some(RowActions {
            draft_label: if pr.draft {
                "Mark ready"
            } else {
                "Convert to draft"
            },
            draft_refusal: down.or_else(|| draft_call_of(pr).err()),
            merge_label: button.map_or("Merge", |shown| shown.label),
            merge_off: merge_refusal.is_some() || button.is_some_and(|shown| shown.disabled),
            merge_refusal,
        })
    }

    pub(crate) fn button(
        &self,
        header: &Header,
        now: Instant,
        refusal: Option<&str>,
    ) -> Option<Button> {
        self.button_of(lead(header)?, now, refusal)
    }

    pub(crate) fn button_of(
        &self,
        pr: &HeaderPr,
        now: Instant,
        refusal: Option<&str>,
    ) -> Option<Button> {
        let reference = reference(&pr.url)?;
        let shown = target_of(pr).ok();
        let busy = |label| {
            Some(Button {
                label,
                disabled: true,
            })
        };
        let label = match self.0.get(&reference) {
            Some(Stage::Merged) => return busy("Merged"),
            Some(Stage::Sent) => return busy("Merging…"),
            Some(Stage::Armed(head, at))
                if shown.as_ref().is_some_and(|shown| shown.head == *head)
                    && now.duration_since(*at) <= ARM =>
            {
                "Press again to merge"
            }
            Some(Stage::Armed(..)) | None => "Merge",
        };

        shown.map(|_| Button {
            label,
            disabled: refusal.is_some(),
        })
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::HeaderRepo;
    use pretty_assertions::assert_eq;

    use super::*;

    const URL: &str = "https://github.com/acme/app/pull/7";

    fn pr() -> HeaderPr {
        HeaderPr {
            number: 7,
            url: URL.to_owned(),
            state: PrState::Mergeable,
            claimed: true,
            head: Some("abc123".to_owned()),
            ..HeaderPr::default()
        }
    }

    fn of(pr: HeaderPr) -> Header {
        Header {
            repos: vec![HeaderRepo {
                prs: vec![pr],
                ..HeaderRepo::default()
            }],
            ..Header::default()
        }
    }

    #[test]
    fn a_row_offers_its_own_prs_actions_and_says_why_merge_is_off() {
        let draft = HeaderPr {
            draft: true,
            ..pr()
        };
        let merges = Merges::default();
        let now = Instant::now();

        let row = merges.row(&draft, now, None, None).expect("open PR");
        assert_eq!(row.draft_label, "Mark ready");
        assert_eq!(row.draft_refusal, None);
        assert_eq!(row.merge_refusal, Some("still a draft"));
        let down = Some("server disconnected");
        let off = merges.row(&pr(), now, down, down).expect("open PR");
        assert_eq!(off.draft_refusal, down);
        assert_eq!(off.merge_refusal, down);
        let landed = HeaderPr {
            state: PrState::Merged,
            ..pr()
        };
        assert_eq!(merges.row(&landed, now, None, None), None);

        let mut sending = Merges::default();
        let target = target_of(&pr()).expect("mergeable");
        sending.press(target.clone(), now);
        let sent = sending.press(target, now).expect("confirmed");
        let told = |merges: &Merges| {
            let row = merges.row(&pr(), now, None, None).expect("open PR");
            (row.merge_label, row.merge_off, row.merge_refusal)
        };
        assert_eq!(told(&sending), ("Merging…", true, None));
        sending.finished(&sent, true);
        assert_eq!(told(&sending), ("Merged", true, None));
    }

    #[test]
    fn a_draft_is_marked_ready_and_an_open_pull_request_goes_back_to_draft() {
        let drafted = |pr| draft_call(&of(pr)).map(|call| call.action);
        let cases = [
            (
                HeaderPr {
                    draft: true,
                    ..pr()
                },
                Ok(Action::PrReady),
            ),
            (pr(), Ok(Action::PrDraft)),
            (
                HeaderPr {
                    claimed: false,
                    ..pr()
                },
                Err("not claimed by this workspace"),
            ),
            (
                HeaderPr {
                    state: PrState::Merged,
                    ..pr()
                },
                Err("already merged"),
            ),
            (
                HeaderPr {
                    state: PrState::Closed,
                    ..pr()
                },
                Err("closed"),
            ),
        ];

        for (pr, expect) in cases {
            assert_eq!(drafted(pr), expect);
        }
    }

    fn wanted() -> Target {
        Target {
            reference: "acme/app#7".to_owned(),
            head: "abc123".to_owned(),
        }
    }

    #[test]
    fn only_what_the_terminal_would_merge_is_offered() {
        let cases = [
            (pr(), Ok(wanted())),
            (
                HeaderPr {
                    state: PrState::Failing,
                    ..pr()
                },
                Err("not mergeable"),
            ),
            (
                HeaderPr {
                    draft: true,
                    ..pr()
                },
                Err("still a draft"),
            ),
            (
                HeaderPr {
                    claimed: false,
                    ..pr()
                },
                Err("not claimed by this workspace"),
            ),
            (
                HeaderPr {
                    stack: vec![7, 8],
                    ..pr()
                },
                Err("stacked: merge it with gh stack"),
            ),
            (
                HeaderPr { head: None, ..pr() },
                Err("the server named no head commit"),
            ),
        ];
        for (pr, expected) in cases {
            assert_eq!(target(&of(pr)), expected);
        }
    }

    #[test]
    fn a_second_press_on_the_same_head_within_five_seconds_merges() {
        let start = Instant::now();
        let moved = Target {
            head: "def456".to_owned(),
            ..wanted()
        };
        let cases = [
            (wanted(), 5, Some(wanted())),
            (wanted(), 6, None),
            (moved, 1, None),
        ];
        for (second, after, sent) in cases {
            let mut merges = Merges::default();

            assert_eq!(merges.press(wanted(), start), None);
            assert_eq!(
                merges.press(second, start + Duration::from_secs(after)),
                sent
            );
        }
    }

    #[test]
    fn a_merge_is_sent_once_and_a_refused_one_can_be_tried_again() {
        let start = Instant::now();
        let header = of(pr());
        let other = Target {
            reference: "acme/lib#3".to_owned(),
            ..wanted()
        };
        let shown = |merges: &Merges| merges.button(&header, start, None);
        let button = |label, disabled| Some(Button { label, disabled });
        let mut merges = Merges::default();
        merges.press(wanted(), start);
        merges.press(wanted(), start);
        merges.press(other, start);

        assert_eq!(merges.press(wanted(), start), None);
        assert_eq!(shown(&merges), button("Merging…", true));
        merges.finished(&wanted(), false);
        assert_eq!(shown(&merges), button("Merge", false));
        merges.press(wanted(), start);
        merges.press(wanted(), start);
        merges.finished(&wanted(), true);
        assert_eq!(shown(&merges), button("Merged", true));
    }

    #[test]
    fn a_disconnected_server_or_an_agent_cannot_merge() {
        let cases = [
            (Server::Connected, false, None),
            (Server::Disconnected, false, Some("server disconnected")),
            (Server::Connected, true, Some("only a person can merge")),
        ];
        for (server, under_agent, expected) in cases {
            assert_eq!(refusal(server, under_agent), expected);
        }
    }

    #[test]
    fn the_call_names_the_shown_head() {
        let call = wanted().call();

        assert_eq!(
            (call.action, Value::Object(call.args)),
            (
                Action::PrMerge,
                serde_json::json!({"ref": "acme/app#7", "head": "abc123"})
            )
        );
    }
}
