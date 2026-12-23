//! Why a workspace record in the state file cannot be trusted (`workspaceFault` of `src/state.ts`).

use serde_json::{Map, Value};

use crate::topcache::describe;

/// The launch env names overbridge sets itself.
const RESERVED_ENV_PREFIX: &str = "OVERBRIDGE_";

/// The agents a record can name; `agy` passes so that a workspace made for it still lists and can be removed.
const AGENT_KINDS: [&str; 2] = ["claude", "agy"];

/// The reasons a merged workspace is kept.
const REMOVAL_BLOCKS: [&str; 1] = ["merged-unsaved"];

fn describe_in(map: &Map<String, Value>, key: &str) -> &'static str {
    describe(map.get(key))
}

/// Whether `text` is an ISO-8601 date or date-time, as overbridge writes them: `2026-12-20`, `2026-12-20T01:02:03.456Z`.
fn is_date(value: Option<&Value>) -> bool {
    let Some(text) = value.and_then(Value::as_str) else {
        return false;
    };
    let digits = |part: &str, len: usize| {
        part.len() == len && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    let (date, time) = text
        .split_once('T')
        .map_or((text, None), |(date, time)| (date, Some(time)));
    let day: Vec<&str> = date.split('-').collect();
    let [year, month, dom] = day.as_slice() else {
        return false;
    };
    let in_range = |part: &str, low: u32, high: u32| {
        part.parse::<u32>()
            .is_ok_and(|found| (low..=high).contains(&found))
    };
    let date_ok = digits(year, 4)
        && digits(month, 2)
        && digits(dom, 2)
        && in_range(month, 1, 12)
        && in_range(dom, 1, 31);

    date_ok && time.is_none_or(is_time)
}

/// The time of day of a date-time: `HH:MM`, optional `:SS` and `.fff`, then `Z` or an offset.
fn is_time(time: &str) -> bool {
    let (clock, zone) = time
        .find(['Z', '+', '-'])
        .map_or((time, ""), |at| time.split_at(at));
    let (hms, fraction) = clock
        .split_once('.')
        .map_or((clock, None), |(hms, fraction)| (hms, Some(fraction)));
    let parts: Vec<&str> = hms.split(':').collect();
    let two = |part: &str, high: u32| {
        part.len() == 2 && part.parse::<u32>().is_ok_and(|found| found <= high)
    };
    let clock_ok = match parts.as_slice() {
        [hour, minute] => two(hour, 24) && two(minute, 59),
        [hour, minute, second] => two(hour, 24) && two(minute, 59) && two(second, 59),
        _ => false,
    };
    let fraction_ok = fraction.is_none_or(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    });
    let zone_ok = match zone.as_bytes() {
        [] | [b'Z'] => true,
        [_, rest @ ..] => {
            let text = String::from_utf8_lossy(rest);
            let (hour, minute) = text.split_once(':').unwrap_or((&text, "00"));

            two(hour, 23) && two(minute, 59)
        }
    };

    clock_ok && fraction_ok && zone_ok
}

fn is_whole(value: &Value) -> bool {
    value.as_f64().is_some_and(|number| number.fract() == 0.0)
}

/// Why the removal fields of a workspace record are wrong.
fn removal_fault(record: &Map<String, Value>) -> Option<String> {
    let has = |key: &str| record.get(key).is_some();
    let bad = |key: &str| format!("state record has {key} as {}", describe_in(record, key));

    if let Some(removing) = record.get("removing") {
        let Some(map) = removing.as_object() else {
            return Some(bad("removing"));
        };

        if !is_date(map.get("since")) {
            return Some("state record's removing has no valid since".to_owned());
        }
    }

    if has("removeError") && !record.get("removeError").is_some_and(Value::is_string) {
        return Some(bad("removeError"));
    }

    if has("removeErrorAt") && !is_date(record.get("removeErrorAt")) {
        return Some(bad("removeErrorAt"));
    }

    if has("removeFailures")
        && !record.get("removeFailures").is_some_and(|count| {
            is_whole(count) && count.as_f64().is_some_and(|number| number >= 0.0)
        })
    {
        return Some(bad("removeFailures"));
    }

    let blocked = record.get("removalBlocked")?;

    (!blocked
        .as_str()
        .is_some_and(|name| REMOVAL_BLOCKS.contains(&name)))
    .then(|| format!("state record has removalBlocked as {blocked}"))
}

fn is_line_range(value: &Value) -> bool {
    value.as_array().is_some_and(|pair| match pair.as_slice() {
        [first, last] => {
            [first, last]
                .iter()
                .all(|bound| is_whole(bound) && bound.as_f64().is_some_and(|number| number >= 1.0))
                && first.as_f64() <= last.as_f64()
        }
        _ => false,
    })
}

fn is_risk_mark(value: &Value) -> bool {
    value.as_object().is_some_and(|mark| {
        ["repo", "file", "why"]
            .iter()
            .all(|key| mark.get(*key).is_some_and(Value::is_string))
            && mark.get("lines").is_none_or(is_line_range)
    })
}

/// Whether `value` is a record with string `text` and `at` and a record of `heads`.
fn is_mark(value: &Value, text: &str) -> bool {
    value.as_object().is_some_and(|mark| {
        mark.get(text).is_some_and(Value::is_string)
            && mark.get("at").is_some_and(Value::is_string)
            && mark.get("heads").is_some_and(Value::is_object)
    })
}

/// Why the cleanup and local review fields of a workspace record are wrong.
fn review_fault(record: &Map<String, Value>) -> Option<String> {
    if record
        .get("cleanup")
        .is_some_and(|mark| !is_mark(mark, "reason"))
    {
        return Some(format!(
            "state record has cleanup as {}",
            describe_in(record, "cleanup")
        ));
    }

    let review = record.get("localReview");

    if review.is_some_and(|mark| !is_mark(mark, "summary")) {
        return Some(format!(
            "state record has localReview as {}",
            describe_in(record, "localReview")
        ));
    }

    let risks = review
        .and_then(Value::as_object)
        .and_then(|mark| mark.get("risks"))?;

    (!risks
        .as_array()
        .is_some_and(|marks| marks.iter().all(is_risk_mark)))
    .then(|| {
        format!(
            "state record has localReview.risks as {}",
            describe(Some(risks))
        )
    })
}

/// Why a launch setting is wrong, or none.
fn launch_fault(launch: &Value) -> Option<&'static str> {
    let Some(map) = launch.as_object() else {
        return Some("expected a mapping with env and args");
    };
    let name_ok = |name: &str| {
        let mut letters = name.chars();

        letters
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && letters.all(|rest| rest.is_ascii_alphanumeric() || rest == '_')
            && !name.starts_with(RESERVED_ENV_PREFIX)
    };
    let env_ok = map
        .get("env")
        .and_then(Value::as_object)
        .is_some_and(|env| {
            env.iter()
                .all(|(name, value)| name_ok(name) && value.is_string())
        });

    if !env_ok {
        return Some("env must map names to strings");
    }

    let args_ok = map
        .get("args")
        .and_then(Value::as_array)
        .is_some_and(|args| args.iter().all(Value::is_string));

    (!args_ok).then_some("args must be a list of strings")
}

/// Why one workspace record in state cannot be trusted (a hand edit, a half-written file), or none when its shape is right.
#[must_use]
pub fn workspace_fault(record: Option<&Value>) -> Option<String> {
    let Some(map) = record.and_then(Value::as_object) else {
        return Some(format!(
            "state record is {}, not a mapping",
            describe(record)
        ));
    };

    match map.get("repos") {
        None => return Some("state record has no repos".to_owned()),
        Some(repos) if !repos.is_object() => {
            return Some(format!(
                "state record has repos as {}",
                describe(Some(repos))
            ));
        }
        Some(_) => {}
    }

    if let Some(fault) = removal_fault(map).or_else(|| review_fault(map)) {
        return Some(fault);
    }

    if let Some(agent) = map.get("agent").filter(|agent| {
        !agent
            .as_str()
            .is_some_and(|kind| AGENT_KINDS.contains(&kind))
    }) {
        return Some(format!("state record has agent as {agent}"));
    }

    map.get("launch")
        .and_then(launch_fault)
        .map(|fault| format!("state record has a bad launch: {fault}"))
}
