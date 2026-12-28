use super::{WEBHOOK_EVENTS, check_bool, default_watch, default_webhooks, not_false, regex_value};
use crate::js::put;
use crate::problems::Problems;
use serde_json::{Value, json};

const WATCH_KEYS: &[&str] = &[
    "enabled",
    "idle-minutes",
    "local-review",
    "local-review-idle-minutes",
    "bots",
    "nudge",
    "nudge-cooldown-minutes",
    "nudge-max",
    "nudge-thaw",
    "draft-hold-hours",
    "skip-main-red",
    "conditional-poll",
    "landed-refresh",
    "automerge",
    "reconcile-minutes",
    "webhooks",
    "auto-sync",
    "session",
    "auto-idle-minutes",
    "auto-context-tokens",
];

const WATCH_BOOLS: [&str; 7] = [
    "auto-sync",
    "automerge",
    "nudge",
    "nudge-thaw",
    "conditional-poll",
    "landed-refresh",
    "local-review",
];

const WEBHOOK_KEYS: &[&str] = &[
    "enabled",
    "port",
    "secret-env",
    "secret-command",
    "max-body-kb",
    "events",
];

fn parse_webhooks(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let mut out = default_webhooks();
    let Some(raw) = raw.filter(|result| !result.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "watch.webhooks",
            &format!("expected a mapping with {}", WEBHOOK_KEYS.join(", ")),
        );

        return out;
    };
    let path = "watch.webhooks";

    pred.unknown_keys(raw, WEBHOOK_KEYS, path);
    check_bool(pred, raw, "enabled", path);
    let port = pred.positive_int(raw, "port", path, Some(65535.0));

    if port.is_some_and(|number| number < 1024) {
        pred.add("watch.webhooks.port", "expected a port from 1024 to 65535");
    }

    let env = raw.get("secret-env");
    let env_ok = |state: &str| {
        let mut ch = state.chars();

        ch.next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
            && ch.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    };

    if let Some(env) = env
        && !env.as_str().is_some_and(env_ok)
    {
        pred.add(
            "watch.webhooks.secret-env",
            "expected the NAME of an environment variable, never the secret itself",
        );
    }

    let command = pred.string_list(raw, "secret-command", path);
    let events = pred.string_list(raw, "events", path);

    for err in events.iter().flatten() {
        if !WEBHOOK_EVENTS.contains(&err.as_str()) {
            pred.add(
                "watch.webhooks.events",
                &format!(
                    "unknown event {err}; expected {}",
                    WEBHOOK_EVENTS.join(", ")
                ),
            );
        }
    }

    put(&mut out, "enabled", not_false(raw, "enabled").into());

    if let Some(number) = port.filter(|number| *number >= 1024) {
        put(&mut out, "port", number.into());
    }

    if let Some(Value::String(state)) = env {
        put(&mut out, "secretEnv", state.clone().into());
    }

    put(
        &mut out,
        "secretCommand",
        json!(command.unwrap_or_default()),
    );

    if let Some(number) = pred.positive_int(raw, "max-body-kb", path, Some(1024.0)) {
        put(&mut out, "maxBodyKb", number.into());
    }

    if let Some(events) = events {
        put(&mut out, "events", json!(events));
    }

    out
}

/// Each wake type and how its session starts when unset.
const SESSION_DEFAULTS: [(&str, &str); 4] = [
    ("conflict", "fresh"),
    ("ci", "resume"),
    ("review", "resume"),
    ("wait", "resume"),
];

/// The parsed block carries only the wake types set away from their default.
fn put_session(pred: &mut Problems, out: &mut Value, raw: Option<&Value>) {
    let keys = SESSION_DEFAULTS.map(|(key, _)| key);
    let Some(raw) = raw.filter(|result| !result.is_null()) else {
        return;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "watch.session",
            &format!("expected a mapping with {}", keys.join(", ")),
        );

        return;
    };
    pred.unknown_keys(raw, &keys, "watch.session");
    let mut changed = serde_json::Map::new();

    for (key, default) in SESSION_DEFAULTS {
        match raw.get(key).map(Value::as_str) {
            None => {}
            Some(Some(set @ ("fresh" | "resume" | "auto"))) => {
                if set != default {
                    changed.insert(key.to_owned(), set.into());
                }
            }
            Some(_) => pred.add(
                &format!("watch.session.{key}"),
                "expected fresh, resume or auto",
            ),
        }
    }
    if !changed.is_empty() {
        put(out, "session", changed.into());
    }
}

fn put_auto_thresholds(pred: &mut Problems, out: &mut Value, raw: &serde_json::Map<String, Value>) {
    for (key, field) in [
        ("auto-idle-minutes", "autoIdleMinutes"),
        ("auto-context-tokens", "autoContextTokens"),
    ] {
        if let Some(set) = pred.positive_int(raw, key, "watch", None) {
            put(out, field, set.into());
        }
    }
}

/// The switches the parsed block carries only when set away from their default.
fn put_changed_switches(out: &mut Value, raw: &serde_json::Map<String, Value>) {
    for (key, field, default) in [
        ("automerge", "automerge", true),
        ("auto-sync", "autoSync", false),
    ] {
        if raw.get(key).and_then(Value::as_bool) == Some(!default) {
            put(out, field, (!default).into());
        }
    }
}

pub(super) fn parse_watch(
    pred: &mut Problems,
    raw: Option<&Value>,
    defer_pattern: &mut dyn FnMut(&mut Problems, &str) -> bool,
) -> Value {
    let mut out = default_watch();
    let Some(raw) = raw.filter(|result| !result.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "watch",
            &format!("expected a mapping with {}", WATCH_KEYS.join(", ")),
        );

        return out;
    };

    pred.unknown_keys(raw, WATCH_KEYS, "watch");
    check_bool(pred, raw, "enabled", "watch");

    for key in WATCH_BOOLS {
        check_bool(pred, raw, key, "watch");
    }

    let bots = pred.string_list(raw, "bots", "watch");
    let mut compiled = Vec::new();

    for source in bots.iter().flatten() {
        if defer_pattern(pred, source) {
            compiled.push(regex_value(source, "i"));
        }
    }

    put(&mut out, "enabled", not_false(raw, "enabled").into());

    for (key, field, fallback) in [
        ("idle-minutes", "idleMinutes", 10),
        ("local-review-idle-minutes", "localReviewIdleMinutes", 30),
    ] {
        put(
            &mut out,
            field,
            pred.positive_int(raw, key, "watch", None)
                .unwrap_or(fallback)
                .into(),
        );
    }

    put_auto_thresholds(pred, &mut out, raw);

    if let Some(on) = raw.get("local-review").and_then(Value::as_bool) {
        put(&mut out, "localReview", on.into());
    }

    if bots.is_some() {
        put(&mut out, "bots", Value::Array(compiled));
    }

    put(&mut out, "nudge", not_false(raw, "nudge").into());

    for (key, field, fallback) in [
        ("nudge-cooldown-minutes", "nudgeCooldownMinutes", 30),
        ("nudge-max", "nudgeMax", 3),
    ] {
        put(
            &mut out,
            field,
            pred.positive_int(raw, key, "watch", None)
                .unwrap_or(fallback)
                .into(),
        );
    }

    put(
        &mut out,
        "nudgeThaw",
        (raw.get("nudge-thaw") == Some(&Value::Bool(true))).into(),
    );
    put(
        &mut out,
        "draftHoldHours",
        pred.whole_int(raw, "draft-hold-hours", "watch")
            .unwrap_or(24)
            .into(),
    );
    put(
        &mut out,
        "skipMainRed",
        not_false(raw, "skip-main-red").into(),
    );
    put(
        &mut out,
        "conditionalPoll",
        not_false(raw, "conditional-poll").into(),
    );
    put(
        &mut out,
        "landedRefresh",
        not_false(raw, "landed-refresh").into(),
    );
    put_changed_switches(&mut out, raw);
    put_session(pred, &mut out, raw.get("session"));
    put(
        &mut out,
        "reconcileMinutes",
        pred.positive_int(raw, "reconcile-minutes", "watch", Some(1440.0))
            .unwrap_or(5)
            .into(),
    );
    put(
        &mut out,
        "webhooks",
        parse_webhooks(pred, raw.get("webhooks")),
    );

    out
}
