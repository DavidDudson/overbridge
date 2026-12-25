use std::time::{Duration, Instant};

use ob_gui_api::{Header, PrState};
use ob_gui_views::ActionCall;
use serde_json::Value;

use crate::pr_header::lead;

pub(crate) const ARM: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) reference: String,
    pub(crate) head: String,
}

impl Target {
    pub(crate) fn call(&self) -> ActionCall {
        ActionCall {
            action: "pr-merge",
            args: [("ref", &self.reference), ("head", &self.head)]
                .into_iter()
                .map(|(key, value)| (key.to_owned(), Value::from(value.clone())))
                .collect(),
        }
    }
}

fn reference(url: &str) -> Option<String> {
    let (_, path) = url.split_once("://")?;
    let mut parts = path.split('/').skip(1);
    let (owner, repo) = (parts.next()?, parts.next()?);
    let number = (parts.next()? == "pull").then(|| parts.next()).flatten()?;

    Some(format!("{owner}/{repo}#{number}"))
}

pub(crate) fn target(header: &Header) -> Result<Target, &'static str> {
    let pr = lead(header).ok_or("no pull request")?;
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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum Merge {
    #[default]
    Idle,
    Armed(Target, Instant),
    Sent(Target),
    Merged(Target),
}

impl Merge {
    pub(crate) fn press(&mut self, target: Target, now: Instant) -> Option<Target> {
        let confirmed = match self {
            Self::Armed(armed, at) => *armed == target && now.duration_since(*at) <= ARM,
            Self::Sent(sent) | Self::Merged(sent) if sent.reference == target.reference => {
                return None;
            }
            Self::Idle | Self::Sent(_) | Self::Merged(_) => false,
        };
        if confirmed {
            *self = Self::Sent(target.clone());
            return Some(target);
        }
        *self = Self::Armed(target, now);

        None
    }

    pub(crate) fn finished(&mut self, target: &Target, merged: bool) {
        if matches!(self, Self::Sent(sent) if sent == target) {
            *self = if merged {
                Self::Merged(target.clone())
            } else {
                Self::Idle
            };
        }
    }

    pub(crate) fn label(&self, header: &Header, now: Instant) -> Option<&'static str> {
        let url = lead(header).and_then(|pr| reference(&pr.url));
        let shown = target(header).ok();
        match self {
            Self::Merged(done) if url.as_ref() == Some(&done.reference) => Some("Merged"),
            Self::Sent(sent) if url.as_ref() == Some(&sent.reference) => Some("Merging…"),
            Self::Armed(armed, at)
                if shown.as_ref() == Some(armed) && now.duration_since(*at) <= ARM =>
            {
                Some("Press again to merge")
            }
            Self::Idle | Self::Armed(..) | Self::Sent(_) | Self::Merged(_) => {
                shown.map(|_| "Merge")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{HeaderPr, HeaderRepo};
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
            let mut merge = Merge::default();

            assert_eq!(merge.press(wanted(), start), None);
            assert_eq!(
                merge.press(second, start + Duration::from_secs(after)),
                sent
            );
        }
    }

    #[test]
    fn a_merge_is_sent_once_and_a_refused_one_can_be_tried_again() {
        let start = Instant::now();
        let header = of(pr());
        let mut merge = Merge::default();
        merge.press(wanted(), start);
        merge.press(wanted(), start);

        assert_eq!(merge.press(wanted(), start), None);
        assert_eq!(merge.label(&header, start), Some("Merging…"));
        merge.finished(&wanted(), false);
        assert_eq!(merge.label(&header, start), Some("Merge"));
        merge.press(wanted(), start);
        merge.press(wanted(), start);
        merge.finished(&wanted(), true);
        assert_eq!(merge.label(&header, start), Some("Merged"));
    }

    #[test]
    fn the_call_names_the_shown_head() {
        let call = wanted().call();

        assert_eq!(
            (call.action, Value::Object(call.args)),
            (
                "pr-merge",
                serde_json::json!({"ref": "acme/app#7", "head": "abc123"})
            )
        );
    }
}
