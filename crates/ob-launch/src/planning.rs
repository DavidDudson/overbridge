//! The `planning` role: its effort follows how full the usage limits are.

use std::path::Path;

use ob_fs::planning::{self, Planning};
use ob_state::Limits;
use serde_json::Value;

/// The fuller window decides; with no current reading the role's own effort applies.
fn choose(role: &Value, limits: Option<Limits>) -> Planning {
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
    let mut chosen = Planning {
        model: text(role.get("model")),
        effort: text(role.get("effort")),
        ..Planning::default()
    };
    let at = role.pointer("/highUsage/at").and_then(Value::as_u64);
    let Some(at) = at else {
        return chosen;
    };
    let used: Vec<(&str, u64)> = limits
        .into_iter()
        .flat_map(|held| [("5-hour", held.five_hour), ("weekly", held.weekly)])
        .filter_map(|(name, window)| Some((name, window?.percent())))
        .collect();
    let tighter = used.iter().max_by_key(|(_, pct)| *pct);

    chosen.reason = Some(match tighter {
        None => "no current usage reading".to_owned(),
        Some((name, pct)) if *pct >= at => {
            chosen.effort = text(role.pointer("/highUsage/effort"));
            format!("{name} limit {pct}% used, at or above {at}%")
        }
        Some((name, pct)) => format!("{name} limit {pct}% used, below {at}%"),
    });

    chosen
}

/// The choice for a launch of `ws` starting now, recorded so a view can show it. None when this launch is
/// no planning run or no `planning` role is set: any recorded choice is cleared, and a launch past
/// planning marks the record done.
pub(crate) fn at_launch(meta: &Path, ws: &str, root: &Value, now_ms: f64) -> Option<Planning> {
    let role = root.pointer("/agentRoles/planning");
    let applies = planning::applies(meta, ws);
    let Some(role) = role.filter(|_| applies) else {
        // this launch starts on no planning choice, so none is left to show
        if let Some(held) = planning::read(meta, ws) {
            let done = held.done || !applies;
            // best effort: a failed write leaves the old choice showing
            drop(planning::write(
                meta,
                ws,
                &Planning {
                    done,
                    ..Planning::default()
                },
            ));
        }

        return None;
    };
    let limits = std::fs::read_to_string(meta.join("limits.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .and_then(|value| Limits::from_value(&value))
        .map(|held| held.current(now_ms));
    let chosen = choose(role, limits);

    drop(planning::write(meta, ws, &chosen));

    Some(chosen)
}

#[cfg(test)]
mod tests {
    use ob_fs::planning::{self, Planning};
    use ob_state::Limits;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::{at_launch, choose};

    #[test]
    fn a_launch_past_planning_forgets_the_choice() {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path();
        let chosen = Planning {
            effort: Some("high".to_owned()),
            reason: Some("no current usage reading".to_owned()),
            ..Planning::default()
        };
        let past = Planning {
            done: true,
            ..Planning::default()
        };

        planning::write(meta, "w", &chosen).expect("record");
        assert_eq!(at_launch(meta, "w", &json!({}), 0.0), None);
        assert_eq!(planning::read(meta, "w"), Some(Planning::default()));

        planning::write(meta, "w", &chosen).expect("record");
        std::fs::create_dir_all(meta.join("phase")).expect("phase folder");
        std::fs::write(meta.join("phase/w.json"), r#"{"phase":"implement"}"#).expect("phase");
        assert_eq!(at_launch(meta, "w", &json!({}), 0.0), None);
        assert_eq!(planning::read(meta, "w"), Some(past));
    }

    #[rstest]
    #[case::low(Some(40.0), Some(12.0), "high", "5-hour limit 40% used, below 75%")]
    #[case::five_hour_tighter(
        Some(80.0),
        Some(12.0),
        "medium",
        "5-hour limit 80% used, at or above 75%"
    )]
    #[case::weekly_tighter(
        Some(10.0),
        Some(75.0),
        "medium",
        "weekly limit 75% used, at or above 75%"
    )]
    #[case::one_window(None, Some(90.0), "medium", "weekly limit 90% used, at or above 75%")]
    #[case::unknown(None, None, "high", "no current usage reading")]
    fn the_tighter_limit_decides_the_effort(
        #[case] five_hour: Option<f64>,
        #[case] weekly: Option<f64>,
        #[case] effort: &str,
        #[case] reason: &str,
    ) {
        let window = |pct: Option<f64>| pct.map(|pct| json!({"pct": pct, "resetsAt": 9}));
        let limits = Limits::from_value(&json!({
            "fiveHour": window(five_hour),
            "weekly": window(weekly),
        }));
        let role = json!({"effort": "high", "highUsage": {"at": 75, "effort": "medium"}});
        let chosen = choose(&role, limits);

        assert_eq!(
            (chosen.effort.as_deref(), chosen.reason.as_deref()),
            (Some(effort), Some(reason))
        );
    }
}
