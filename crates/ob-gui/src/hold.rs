//! The words and icon of a held workspace.

use ob_gui_api::{HoldFace, HoldKind, HoldWait, Token};
use ob_proto::gui::{Hold, HoldMeter, HoldReading, HoldReason};

use crate::fleet::age;
use crate::lucide::Lucide;

const YOU: &str = "Only you can thaw it.";

const fn wait(text: String) -> HoldWait {
    HoldWait {
        text,
        url: None,
        ws: None,
        checks: false,
    }
}

fn reading(one: &HoldReading) -> HoldWait {
    let meter = match one.meter {
        HoldMeter::Cpu => "CPU",
        HoldMeter::Memory => "Memory",
        HoldMeter::Unknown => "Load",
    };

    wait(format!(
        "{meter} {}%, to drop under {}%",
        one.pct, one.under
    ))
}

/// What a blocked workspace names, and whether it is still on its way.
fn blockers(hold: &Hold, title: Option<&str>) -> Vec<HoldWait> {
    let pr = hold.pr.as_ref().map(|pr| HoldWait {
        url: Some(format!("https://github.com/{}/pull/{}", pr.slug, pr.number)),
        ..wait(if hold.gone {
            format!("{}#{} closed, not merged", pr.slug, pr.number)
        } else {
            format!("{}#{} to merge", pr.slug, pr.number)
        })
    });
    let workspace = hold.workspace.as_ref().map(|ws| {
        if hold.gone {
            wait(format!("workspace {ws} removed, not merged"))
        } else {
            HoldWait {
                ws: Some(ws.clone()),
                ..wait(title.map_or_else(
                    || format!("workspace {ws}"),
                    |title| format!("workspace {title} ({ws})"),
                ))
            }
        }
    });
    let armada = hold.armada.as_ref().map(|name| {
        let named = hold.item.as_ref().map_or_else(
            || format!("an item of armada {name}"),
            |item| format!("{item} in armada {name}"),
        );

        HoldWait {
            url: hold.item_url.clone(),
            ..wait(if hold.gone {
                format!("{named} stalled or dropped")
            } else {
                named
            })
        }
    });

    pr.into_iter().chain(workspace).chain(armada).collect()
}

fn blocked_label(hold: &Hold) -> String {
    let other = || {
        let armada = || hold.armada.as_ref().map(|name| format!("armada {name}"));

        hold.workspace
            .clone()
            .or_else(|| hold.item.clone())
            .or_else(armada)
    };

    hold.pr.as_ref().map_or_else(
        || other().map_or_else(|| "blocked".to_owned(), |name| format!("waits on {name}")),
        |pr| format!("waits on PR #{}", pr.number),
    )
}

fn check_waits(hold: &Hold) -> Vec<HoldWait> {
    hold.checks
        .iter()
        .map(|check| HoldWait {
            checks: true,
            ..wait(format!("check {check}"))
        })
        .collect()
}

/// Only one with no tab can be thawed; a `Stranded` hold keeps its tab.
fn stranded(hold: &Hold) -> HoldFace {
    let tabless = hold.reason != HoldReason::Stranded;

    HoldFace {
        kind: HoldKind::Gone,
        label: "trigger gone".to_owned(),
        why: "What it waited for can no longer happen.",
        waits: hold.why.clone().map(wait).into_iter().collect(),
        thaws: if tabless {
            YOU
        } else {
            "Tell its agent what to do next."
        },
        since: hold.since,
        thaw: tabless,
    }
}

/// `title` is the blocking workspace's, when it has one.
pub(crate) fn words(hold: &Hold, title: Option<&str>) -> HoldFace {
    let face = |kind, label: &str, why, waits, thaws| HoldFace {
        kind,
        label: label.to_owned(),
        why,
        waits,
        thaws,
        since: hold.since,
        thaw: true,
    };
    let readings = || {
        if hold.machine.is_empty() {
            vec![wait("the machine to calm down".to_owned())]
        } else {
            hold.machine.iter().map(reading).collect()
        }
    };

    match hold.reason {
        _ if hold.why.is_some() && hold.reason != HoldReason::Blocked => stranded(hold),
        HoldReason::Blocked if hold.gone => face(
            HoldKind::Gone,
            "blocker gone",
            if hold.armada.is_some() {
                "The armada item it waited on stalled or was lost."
            } else {
                "What it waited on was removed or closed without merging."
            },
            blockers(hold, title)
                .into_iter()
                .chain(hold.why.clone().map(wait))
                .collect(),
            YOU,
        ),
        HoldReason::Blocked => {
            let waits = blockers(hold, title);
            let thaws = if hold.pr.is_some() {
                "Thaws when the PR merges, or needs a fix."
            } else if hold.workspace.is_some() {
                "Thaws when that workspace merges, or a task message arrives."
            } else if hold.armada.is_some() {
                "The armada thaws it when the item lands."
            } else {
                YOU
            };

            face(
                HoldKind::Blocked,
                &blocked_label(hold),
                "Blocked on other work.",
                waits,
                thaws,
            )
        }
        HoldReason::Paused => face(
            HoldKind::Pressure,
            "machine pressure",
            "Paused to relieve the machine.",
            readings(),
            "Thaws when the machine is calm, or an inbox event arrives.",
        ),
        HoldReason::LocalReview => face(
            HoldKind::Review,
            "local review",
            "It waits on your review.",
            Vec::new(),
            "Thaws when you answer the review, or a check result arrives.",
        ),
        HoldReason::CheckWait => face(
            HoldKind::Check,
            "waiting on a check",
            "Its agent ended to wait for a check.",
            check_waits(hold),
            "Thaws when the check reports.",
        ),
        HoldReason::InboxWait => face(
            HoldKind::Inbox,
            "waiting on the inbox",
            "Its agent ended to wait for a message.",
            Vec::new(),
            "Thaws when an inbox event arrives.",
        ),
        HoldReason::Asleep => HoldFace {
            thaw: false,
            ..face(
                HoldKind::Asleep,
                "stopped, machine pressure",
                "Its processes are stopped to relieve the machine.",
                readings(),
                "Resumes when the machine is calm.",
            )
        },
        HoldReason::ArmadaPaused
        | HoldReason::Frozen
        | HoldReason::Stranded
        | HoldReason::Unknown => {
            let (label, why, thaws) = stopped(hold.reason);

            face(HoldKind::Frozen, label, why, Vec::new(), thaws)
        }
    }
}

/// The label, reason and way out of a workspace frozen by a choice.
fn stopped(reason: HoldReason) -> (&'static str, &'static str, &'static str) {
    if reason == HoldReason::ArmadaPaused {
        (
            "armada paused",
            "Its armada is paused.",
            "Thaws when the armada is resumed.",
        )
    } else {
        ("iceboxed", "Iceboxed by hand.", YOU)
    }
}

pub(crate) const fn icon(kind: HoldKind) -> (Lucide, Token) {
    match kind {
        HoldKind::Frozen => (Lucide::Snowflake, Token::InkMuted),
        HoldKind::Blocked => (Lucide::OctagonAlert, Token::InkMuted),
        HoldKind::Gone => (Lucide::TriangleAlert, Token::StatusFailed),
        HoldKind::Pressure => (Lucide::Cpu, Token::InkMuted),
        HoldKind::Review => (Lucide::FileDiff, Token::InkMuted),
        HoldKind::Check => (Lucide::Hourglass, Token::InkMuted),
        HoldKind::Inbox => (Lucide::Inbox, Token::InkMuted),
        HoldKind::Asleep => (Lucide::MemoryStick, Token::InkMuted),
    }
}

pub(crate) fn since(at: u64, now: u64) -> String {
    format!("{} ago", age(now.saturating_sub(at) / 1000))
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{HoldFace, HoldKind};
    use ob_proto::gui::{Hold, HoldMeter, HoldPr, HoldReading, HoldReason};
    use pretty_assertions::assert_eq;

    use super::{since, words};

    fn hold(reason: HoldReason) -> Hold {
        Hold {
            reason,
            standing: None,
            why: None,
            since: None,
            pr: None,
            workspace: None,
            armada: None,
            item: None,
            item_url: None,
            gone: false,
            checks: Vec::new(),
            machine: Vec::new(),
        }
    }

    fn said(face: &HoldFace) -> (HoldKind, &str, Vec<&str>, bool) {
        let waits = face.waits.iter().map(|one| one.text.as_str()).collect();

        (face.kind, face.label.as_str(), waits, face.thaw)
    }

    #[test]
    fn a_blocking_workspace_is_named_by_its_title_and_name() {
        let face = words(
            &Hold {
                workspace: Some("w1".to_owned()),
                ..hold(HoldReason::Blocked)
            },
            Some("Add dark mode"),
        );

        assert_eq!(said(&face).2, ["workspace Add dark mode (w1)"]);
    }

    #[test]
    fn a_held_workspace_names_what_it_waits_on() {
        let pr = Some(HoldPr {
            slug: "acme/app".to_owned(),
            number: 7,
        });
        let machine = vec![HoldReading {
            meter: HoldMeter::Cpu,
            pct: 96,
            under: 72,
        }];
        let cases = [
            (
                Hold {
                    pr: pr.clone(),
                    ..hold(HoldReason::Blocked)
                },
                (
                    HoldKind::Blocked,
                    "waits on PR #7",
                    vec!["acme/app#7 to merge"],
                    true,
                ),
            ),
            (
                Hold {
                    pr,
                    gone: true,
                    ..hold(HoldReason::Blocked)
                },
                (
                    HoldKind::Gone,
                    "blocker gone",
                    vec!["acme/app#7 closed, not merged"],
                    true,
                ),
            ),
            (
                Hold {
                    workspace: Some("ws1".to_owned()),
                    gone: true,
                    ..hold(HoldReason::Blocked)
                },
                (
                    HoldKind::Gone,
                    "blocker gone",
                    vec!["workspace ws1 removed, not merged"],
                    true,
                ),
            ),
            (
                Hold {
                    armada: Some("night".to_owned()),
                    item: Some("app#7".to_owned()),
                    ..hold(HoldReason::Blocked)
                },
                (
                    HoldKind::Blocked,
                    "waits on app#7",
                    vec!["app#7 in armada night"],
                    true,
                ),
            ),
            (
                Hold {
                    machine: machine.clone(),
                    ..hold(HoldReason::Paused)
                },
                (
                    HoldKind::Pressure,
                    "machine pressure",
                    vec!["CPU 96%, to drop under 72%"],
                    true,
                ),
            ),
            (
                Hold {
                    machine,
                    ..hold(HoldReason::Asleep)
                },
                (
                    HoldKind::Asleep,
                    "stopped, machine pressure",
                    vec!["CPU 96%, to drop under 72%"],
                    false,
                ),
            ),
            (
                hold(HoldReason::ArmadaPaused),
                (HoldKind::Frozen, "armada paused", Vec::new(), true),
            ),
            (
                hold(HoldReason::Unknown),
                (HoldKind::Frozen, "iceboxed", Vec::new(), true),
            ),
        ];

        for (input, want) in cases {
            assert_eq!(said(&words(&input, None)), want);
        }
        assert_eq!(since(1_000, 7_201_000), "2h ago");
    }
}
