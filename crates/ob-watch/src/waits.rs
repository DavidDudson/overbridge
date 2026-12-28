//! Waits: the conditions a workspace registers, and when each is met or can no longer be.

use ob_proto::state::{State, Wait, WaitKind, Workspace};
use ob_time::parse_utc;

use crate::blocker::{BlockReads, parse_pr_blocker, seen_of};

/// What the shell shows when a condition cannot be read.
pub const WAIT_FORMS: &str = "pr-merged:<pr>, pr-broken:<pr>, pr-passes:<pr> (owner/name#n or a PR URL), after:<time such as 30m, 2h or 1d, or an ISO UTC time>";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitVerdict {
    Pending,
    /// The read failed or did not ask for it.
    Unread,
    Met(String),
    /// It can no longer be met.
    Gone(String),
}

fn duration_ms(text: &str) -> Option<u64> {
    let (number, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
    let scale: u64 = match unit {
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };

    number
        .parse::<u64>()
        .ok()
        .filter(|count| *count > 0)?
        .checked_mul(scale)
}

/// The wait `text` names, registered at `now_ms`.
#[must_use]
pub fn parse_wait(text: &str, now_ms: u64) -> Option<Wait> {
    let (name, target) = text.split_once(':')?;
    let wait = |kind| Wait {
        kind,
        since: ob_time::iso_text(now_ms),
        slug: None,
        number: None,
        at: None,
        extra: ob_proto::Extra::new(),
    };
    let pr = |kind| {
        parse_pr_blocker(target).map(|pr| Wait {
            slug: Some(pr.slug),
            number: Some(pr.pr),
            ..wait(kind)
        })
    };

    match name {
        "pr-merged" => pr(WaitKind::PrMerged),
        "pr-broken" => pr(WaitKind::PrBroken),
        "pr-passes" => pr(WaitKind::PrPasses),
        "after" => duration_ms(target)
            .and_then(|length| now_ms.checked_add(length))
            .or_else(|| parse_utc(target))
            .map(|at| Wait {
                at: Some(at),
                ..wait(WaitKind::After)
            }),
        _ => None,
    }
}

/// The wait in words.
#[must_use]
pub fn describe_wait(wait: &Wait) -> String {
    let pr = || {
        format!(
            "{}#{}",
            wait.slug.as_deref().unwrap_or("?"),
            wait.number.unwrap_or_default()
        )
    };

    match &wait.kind {
        WaitKind::PrMerged => format!("{} to merge", pr()),
        WaitKind::PrBroken => format!("{} to fail CI or conflict", pr()),
        WaitKind::PrPasses => format!("CI to pass on {}", pr()),
        WaitKind::After => format!(
            "the time {}",
            ob_time::iso_text(wait.at.unwrap_or_default())
        ),
        WaitKind::Unrecognized(kind) => format!("{kind} (from a newer build)"),
    }
}

fn pr_verdict(wait: &Wait, reads: &BlockReads) -> WaitVerdict {
    let (Some(slug), Some(number)) = (wait.slug.as_deref(), wait.number) else {
        return WaitVerdict::Unread;
    };
    let name = format!("{slug}#{number}");
    let item = match reads
        .get(&slug.to_lowercase())
        .and_then(|by_pr| by_pr.get(&number))
    {
        None => return WaitVerdict::Unread,
        Some(None) => return WaitVerdict::Gone(format!("{name} does not exist")),
        Some(Some(item)) => item,
    };
    let now = seen_of(item);

    match (&wait.kind, item.state.as_str()) {
        (WaitKind::PrMerged, "MERGED") => WaitVerdict::Met(format!("{name} merged")),
        (_, "MERGED") => WaitVerdict::Gone(format!("{name} merged first")),
        (_, state) if state != "OPEN" => {
            WaitVerdict::Gone(format!("{name} was closed without merging"))
        }
        (WaitKind::PrBroken, _) if now.ci.is_some() => {
            WaitVerdict::Met(format!("CI failed on {name}"))
        }
        (WaitKind::PrBroken, _) if now.conflict.is_some() => {
            WaitVerdict::Met(format!("{name} has a merge conflict"))
        }
        (WaitKind::PrPasses, _) if item.checks.as_deref() == Some("SUCCESS") => {
            WaitVerdict::Met(format!("CI passed on {name}"))
        }
        _ => WaitVerdict::Pending,
    }
}

#[must_use]
pub fn wait_verdict(wait: &Wait, reads: &BlockReads, now_ms: u64) -> WaitVerdict {
    match &wait.kind {
        WaitKind::PrMerged | WaitKind::PrBroken | WaitKind::PrPasses => pr_verdict(wait, reads),
        WaitKind::After => match wait.at {
            Some(at) if now_ms >= at => {
                WaitVerdict::Met(format!("the time {} passed", ob_time::iso_text(at)))
            }
            _ => WaitVerdict::Pending,
        },
        WaitKind::Unrecognized(_) => WaitVerdict::Pending,
    }
}

/// The one event a workspace's waits end in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitEnd {
    pub ws: String,
    /// Inbox id: one per registration.
    pub id: String,
    pub met: bool,
    pub why: String,
    /// The waits this was judged on.
    pub waits: Vec<Wait>,
}

impl WaitEnd {
    #[must_use]
    pub fn prompt(&self) -> String {
        let lead = if self.met {
            "What you waited for happened"
        } else {
            "What you waited for can no longer happen"
        };

        format!(
            "{lead}: {}. All your waits are cleared. If you still wait on something, register it with the `wait` tool. If not, continue your work.",
            self.why
        )
    }
}

/// The first met wait, else the first that can no longer be met.
fn end_of(ws: &str, waits: &[Wait], reads: &BlockReads, now_ms: u64) -> Option<WaitEnd> {
    let verdicts: Vec<(&Wait, WaitVerdict)> = waits
        .iter()
        .map(|wait| (wait, wait_verdict(wait, reads, now_ms)))
        .collect();
    let met = verdicts.iter().find_map(|(wait, verdict)| match verdict {
        WaitVerdict::Met(why) => Some((*wait, true, why)),
        WaitVerdict::Pending | WaitVerdict::Unread | WaitVerdict::Gone(_) => None,
    });
    let gone = || {
        verdicts.iter().find_map(|(wait, verdict)| match verdict {
            WaitVerdict::Gone(why) => Some((*wait, false, why)),
            WaitVerdict::Pending | WaitVerdict::Unread | WaitVerdict::Met(_) => None,
        })
    };
    let (wait, met, why) = met.or_else(gone)?;

    Some(WaitEnd {
        ws: ws.to_owned(),
        id: format!("wait:{}:{}", wait.since, describe_wait(wait)),
        met,
        why: why.clone(),
        waits: waits.to_vec(),
    })
}

/// Workspaces with waits, skipping those being removed.
pub fn waiting(
    state: &State,
    removing: impl Fn(&Workspace) -> bool,
) -> impl Iterator<Item = (&str, &[Wait])> {
    state
        .workspaces
        .iter()
        .filter(move |(_, workspace)| !removing(workspace))
        .filter_map(|(ws, workspace)| Some((ws.as_str(), workspace.waits.as_deref()?)))
}

/// Every workspace whose waits ended.
pub fn wait_ends(
    state: &State,
    removing: impl Fn(&Workspace) -> bool,
    reads: &BlockReads,
    now_ms: u64,
) -> Vec<WaitEnd> {
    waiting(state, removing)
        .filter_map(|(ws, waits)| end_of(ws, waits, reads, now_ms))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ob_gh::GhItem;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::{WaitVerdict, end_of, parse_wait, wait_verdict};
    use crate::blocker::BlockReads;

    fn reads(item: Option<serde_json::Value>) -> BlockReads {
        let item: Option<GhItem> = item.map(|item| serde_json::from_value(item).expect("an item"));

        BTreeMap::from([("o/r".to_owned(), BTreeMap::from([(5, item)]))])
    }

    fn pr(state: &str, checks: &str, mergeable: &str) -> serde_json::Value {
        json!({
            "number": 5, "kind": "pr", "repo": "o/r", "labels": [], "complete": true, "title": "", "state": state, "url": "",
            "checks": checks, "mergeable": mergeable, "headSha": "abc"
        })
    }

    fn word(verdict: &WaitVerdict) -> &'static str {
        match verdict {
            WaitVerdict::Pending => "pending",
            WaitVerdict::Unread => "unread",
            WaitVerdict::Met(_) => "met",
            WaitVerdict::Gone(_) => "gone",
        }
    }

    #[rstest]
    #[case::merged("pr-merged", Some(pr("MERGED", "SUCCESS", "UNKNOWN")), "met")]
    #[case::still_open("pr-merged", Some(pr("OPEN", "FAILURE", "CONFLICTING")), "pending")]
    #[case::closed("pr-merged", Some(pr("CLOSED", "SUCCESS", "UNKNOWN")), "gone")]
    #[case::missing("pr-merged", None, "gone")]
    #[case::ci_failed("pr-broken", Some(pr("OPEN", "FAILURE", "MERGEABLE")), "met")]
    #[case::conflict("pr-broken", Some(pr("OPEN", "SUCCESS", "CONFLICTING")), "met")]
    #[case::healthy("pr-broken", Some(pr("OPEN", "PENDING", "MERGEABLE")), "pending")]
    #[case::merged_before_breaking("pr-broken", Some(pr("MERGED", "SUCCESS", "UNKNOWN")), "gone")]
    #[case::passed("pr-passes", Some(pr("OPEN", "SUCCESS", "MERGEABLE")), "met")]
    #[case::running("pr-passes", Some(pr("OPEN", "PENDING", "MERGEABLE")), "pending")]
    fn a_pr_wait_is_judged_on_the_read(
        #[case] kind: &str,
        #[case] item: Option<serde_json::Value>,
        #[case] expected: &str,
    ) {
        let wait = parse_wait(&format!("{kind}:o/r#5"), 0).expect("a wait");

        assert_eq!(word(&wait_verdict(&wait, &reads(item), 0)), expected);
    }

    #[rstest]
    #[case("after:30s", Some(31_000))]
    #[case("after:2h", Some(7_201_000))]
    #[case("after:1970-01-01T00:01:00Z", Some(60_000))]
    #[case("after:0m", None)]
    #[case("after:soon", None)]
    #[case("pr-merged:nope", None)]
    #[case("later:o/r#5", None)]
    fn a_time_wait_is_parsed(#[case] text: &str, #[case] expected: Option<u64>) {
        assert_eq!(parse_wait(text, 1_000).and_then(|wait| wait.at), expected);
    }

    #[test]
    fn the_first_met_wait_wins_over_an_earlier_impossible_one() {
        let waits = [
            parse_wait("pr-passes:o/r#5", 0).expect("a wait"),
            parse_wait("after:1s", 0).expect("a wait"),
        ];
        let end = end_of("w1", &waits, &reads(None), 1_000).expect("an end");

        assert_eq!(
            (end.met, end.why.as_str()),
            (true, "the time 1970-01-01T00:00:01.000Z passed")
        );
    }
}
