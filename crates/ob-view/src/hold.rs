//! Why a workspace is frozen, paused or stopped, and what it waits on.

use std::collections::BTreeMap;

use ob_proto::gui::{Hold, HoldPr, HoldReading, HoldReason, HoldStanding};
use ob_proto::state::{Blocked, IceboxReason, Standing, item_lost};
use ob_worklist::epoch_ms;
use serde::Deserialize;
use serde_json::Value;

use crate::sidebar::IceboxIn;

/// What a held workspace waits on that `state.json` does not say. Only obd reads the reclaimer.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Holds {
    /// Workspaces whose processes the pressure loop stopped, by the epoch ms it did.
    pub asleep: BTreeMap<String, u64>,
    /// What the machine has to drop before the loop resumes or thaws anything.
    pub machine: Vec<HoldReading>,
    /// The programs of each workspace's queued or running checks.
    pub checks: BTreeMap<String, Vec<String>>,
    /// Each armada's item keys, by name, and whether the item is stalled.
    pub armadas: BTreeMap<String, BTreeMap<String, bool>>,
}

const fn blank(reason: HoldReason, since: Option<u64>) -> Hold {
    Hold {
        reason,
        standing: None,
        why: None,
        since,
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

/// An iceboxed record with no reason is blocked if it names a blocker, else frozen.
fn reason_of(iceboxed: &IceboxIn) -> HoldReason {
    let Some(named) = iceboxed.reason.as_ref().and_then(Value::as_str) else {
        return if iceboxed.blocked.is_some() {
            HoldReason::Blocked
        } else {
            HoldReason::Frozen
        };
    };

    serde_json::from_value(Value::from(named)).unwrap_or(HoldReason::Unknown)
}

fn iced(ws: &str, iceboxed: &IceboxIn, holds: &Holds) -> Hold {
    let since = iceboxed
        .since
        .as_ref()
        .and_then(Value::as_str)
        .and_then(epoch_ms)
        .and_then(|at| u64::try_from(at).ok());
    let hold = blank(reason_of(iceboxed), since);

    match hold.reason {
        HoldReason::Blocked => {
            let raw = iceboxed.blocked.as_ref();
            let text = |key| raw?.get(key)?.as_str().map(str::to_owned);
            let hold = Hold {
                item: text("onItem"),
                item_url: text("onUrl"),
                ..hold
            };

            unless_lost(
                waiting_on(hold, raw.and_then(|raw| Blocked::deserialize(raw).ok())),
                holds,
            )
        }
        HoldReason::Paused => Hold {
            machine: holds.machine.clone(),
            ..hold
        },
        HoldReason::CheckWait => Hold {
            checks: holds.checks.get(ws).cloned().unwrap_or_default(),
            ..hold
        },
        HoldReason::Frozen
        | HoldReason::LocalReview
        | HoldReason::InboxWait
        | HoldReason::ArmadaPaused
        | HoldReason::Asleep
        | HoldReason::Stranded
        | HoldReason::Unknown => hold,
    }
}

fn waiting_on(hold: Hold, blocked: Option<Blocked>) -> Hold {
    let Some(blocked) = blocked else {
        return hold;
    };

    Hold {
        pr: blocked.on_pr.map(|pr| HoldPr {
            slug: pr.slug,
            number: pr.pr,
        }),
        workspace: blocked.on.map(|on| on.ws),
        armada: blocked.armada,
        gone: blocked.gone.is_some(),
        ..hold
    }
}

/// A stalled or dropped item will not land by itself. An armada that was not read says nothing.
fn unless_lost(hold: Hold, holds: &Holds) -> Hold {
    let lost = hold
        .armada
        .as_ref()
        .and_then(|name| holds.armadas.get(name))
        .zip(hold.item.as_ref())
        .is_some_and(|(items, item)| item_lost(items, item));

    Hold {
        gone: hold.gone || lost,
        ..hold
    }
}

pub(crate) const fn wire_standing(standing: Standing) -> HoldStanding {
    match standing {
        Standing::Paused => HoldStanding::Paused,
        Standing::Iceboxed => HoldStanding::Iceboxed,
        Standing::LocalReview => HoldStanding::LocalReview,
    }
}

/// The stored reason of a record, read by the one derivation in `ob_proto`.
fn stored_reason(iceboxed: &IceboxIn) -> IceboxReason {
    let named = iceboxed.reason.as_ref().and_then(Value::as_str);
    let unnamed = if iceboxed.blocked.is_some() {
        "blocked"
    } else {
        "frozen"
    };

    IceboxReason::deserialize(Value::from(named.unwrap_or(unnamed)))
        .unwrap_or_else(|_| IceboxReason::Unrecognized(String::new()))
}

/// None for a workspace that is neither held, stopped nor stranded. `stranded` is why none of its waits can be met.
pub(crate) fn hold_of(
    ws: &str,
    iceboxed: Option<&IceboxIn>,
    stranded: Option<&str>,
    holds: &Holds,
) -> Option<Hold> {
    let why = stranded.map(str::to_owned);
    let held = |iceboxed: &IceboxIn| {
        let hold = iced(ws, iceboxed, holds);
        // only an inbox wait hangs on the waits; checks and blockers wake it anyway
        let why = why
            .clone()
            .filter(|_| matches!(stored_reason(iceboxed), IceboxReason::InboxWait));
        let gone = hold.gone || why.is_some();
        let lost = iceboxed
            .blocked
            .as_ref()
            .and_then(|on| on.pointer("/gone/why"))
            .and_then(Value::as_str)
            .map(str::to_owned);

        Hold {
            standing: Some(wire_standing(stored_reason(iceboxed).standing(gone))),
            why: why.or(lost),
            gone,
            ..hold
        }
    };
    let open = || {
        let stuck = why.as_ref().map(|why| Hold {
            standing: Some(wire_standing(IceboxReason::InboxWait.standing(true))),
            why: Some(why.clone()),
            gone: true,
            ..blank(HoldReason::Stranded, None)
        });

        stuck.or_else(|| {
            holds.asleep.get(ws).map(|since| Hold {
                standing: Some(wire_standing(IceboxReason::Paused.standing(false))),
                machine: holds.machine.clone(),
                ..blank(HoldReason::Asleep, Some(*since))
            })
        })
    };

    iceboxed.map_or_else(open, |iceboxed| Some(held(iceboxed)))
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::HoldMeter;
    use serde_json::json;

    use super::*;

    fn held(record: Value) -> Option<Hold> {
        let iceboxed: IceboxIn = serde_json::from_value(record).expect("record");
        let holds = Holds {
            asleep: BTreeMap::new(),
            machine: vec![HoldReading {
                meter: HoldMeter::Cpu,
                pct: 96,
                under: 72,
            }],
            checks: BTreeMap::from([("w".to_owned(), vec!["cargo".to_owned()])]),
            armadas: BTreeMap::from([(
                "night".to_owned(),
                BTreeMap::from([("app#7".to_owned(), false), ("app#9".to_owned(), true)]),
            )]),
        };

        hold_of("w", Some(&iceboxed), None, &holds)
    }

    /// The hold without what the standing adds, which its own test covers.
    fn bare(hold: Hold) -> Hold {
        Hold {
            standing: None,
            why: None,
            ..hold
        }
    }

    #[test]
    fn a_held_record_stands_as_its_trigger_allows() {
        let cases = [
            (json!({}), HoldStanding::Iceboxed),
            (json!({"reason": "check-wait"}), HoldStanding::Paused),
            (json!({"reason": "local review"}), HoldStanding::LocalReview),
            (
                json!({"reason": "blocked", "blocked": {"armada": "night", "onItem": "app#7"}}),
                HoldStanding::Paused,
            ),
            (
                json!({"reason": "blocked", "blocked": {"armada": "night", "onItem": "app#9"}}),
                HoldStanding::Iceboxed,
            ),
        ];

        for (record, want) in cases {
            let standing = held(record.clone()).and_then(|hold| hold.standing);

            assert_eq!(standing, Some(want), "{record}");
        }
    }

    #[test]
    fn unmet_waits_leave_dead_only_what_they_would_resume() {
        let holds = Holds::default();
        let cases = [
            ("inbox-wait", (HoldStanding::Iceboxed, true)),
            ("check-wait", (HoldStanding::Paused, false)),
        ];

        for (reason, want) in cases {
            let iceboxed: IceboxIn =
                serde_json::from_value(json!({ "reason": reason })).expect("record");
            let hold = hold_of("w", Some(&iceboxed), Some("closed"), &holds).expect("held");

            assert_eq!(
                (hold.standing, hold.gone),
                (Some(want.0), want.1),
                "{reason}"
            );
        }
    }

    #[test]
    fn a_record_says_why_it_is_held_and_what_it_waits_on() {
        let reading = HoldReading {
            meter: HoldMeter::Cpu,
            pct: 96,
            under: 72,
        };
        let since = Some(1_767_225_600_000);
        let cases = [
            (json!({}), blank(HoldReason::Frozen, None)),
            (
                json!({"since": "2026-01-01T00:00:00Z", "reason": "frozen"}),
                blank(HoldReason::Frozen, since),
            ),
            (
                json!({"reason": "from-a-newer-build"}),
                blank(HoldReason::Unknown, None),
            ),
            // no reason, but a blocker
            (
                json!({"blocked": {"onPr": {"slug": "acme/app", "pr": 7}}}),
                Hold {
                    pr: Some(HoldPr {
                        slug: "acme/app".to_owned(),
                        number: 7,
                    }),
                    ..blank(HoldReason::Blocked, None)
                },
            ),
            (
                json!({"reason": "blocked", "blocked": {"on": {"ws": "b"}, "gone": {"at": "x", "why": "removed"}}}),
                Hold {
                    workspace: Some("b".to_owned()),
                    gone: true,
                    ..blank(HoldReason::Blocked, None)
                },
            ),
            (
                json!({"reason": "blocked", "blocked": {"armada": "night", "onItem": "app#5"}}),
                Hold {
                    armada: Some("night".to_owned()),
                    item: Some("app#5".to_owned()),
                    gone: true,
                    ..blank(HoldReason::Blocked, None)
                },
            ),
            (
                json!({"reason": "blocked", "blocked": {"armada": "night", "onItem": "app#9"}}),
                Hold {
                    armada: Some("night".to_owned()),
                    item: Some("app#9".to_owned()),
                    gone: true,
                    ..blank(HoldReason::Blocked, None)
                },
            ),
            (
                json!({"reason": "blocked", "blocked": {"armada": "night", "onItem": "app#7", "onUrl": "https://github.com/acme/app/issues/7"}}),
                Hold {
                    armada: Some("night".to_owned()),
                    item: Some("app#7".to_owned()),
                    item_url: Some("https://github.com/acme/app/issues/7".to_owned()),
                    ..blank(HoldReason::Blocked, None)
                },
            ),
            (
                json!({"reason": "paused"}),
                Hold {
                    machine: vec![reading],
                    ..blank(HoldReason::Paused, None)
                },
            ),
            (
                json!({"reason": "check-wait"}),
                Hold {
                    checks: vec!["cargo".to_owned()],
                    ..blank(HoldReason::CheckWait, None)
                },
            ),
        ];

        for (record, want) in cases {
            assert_eq!(held(record.clone()).map(bare), Some(want), "{record}");
        }
    }

    #[test]
    fn a_stopped_workspace_is_asleep_and_any_other_is_not_held() {
        let holds = Holds {
            asleep: BTreeMap::from([("a".to_owned(), 5)]),
            ..Holds::default()
        };

        assert_eq!(
            (
                hold_of("a", None, None, &holds).map(bare),
                hold_of("b", None, None, &holds)
            ),
            (Some(blank(HoldReason::Asleep, Some(5))), None)
        );
    }
}
