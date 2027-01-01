use super::{
    Block, block, check_bool, default_machine, default_reclaim, default_request,
    default_review_env, not_false,
};
use crate::js::{def, put};
use crate::problems::Problems;
use crate::root_request::allow_entry;
use ob_shellview::Vocabulary;
use serde_json::{Value, json};

const REQUEST_KEYS: &[&str] = &[
    "enabled",
    "allow",
    "env",
    "max-pending",
    "expiry-seconds",
    "timeout-seconds",
    "max-per-hour",
    "output-bytes",
    "grant-hours",
    "prompts",
    "prompt-timeout-seconds",
];

const RECLAIM_KEYS: &[&str] = &[
    "enabled",
    "cpu-percent",
    "memory-percent",
    "samples",
    "grace-seconds",
    "machine",
];

const MACHINE_KEYS: &[&str] = &[
    "enabled",
    "dry-run",
    "cpu-limit",
    "memory-percent",
    "memory-critical",
    "swap-rate",
    "psi-memory",
    "psi-cpu",
    "samples",
    "clear-samples",
    "cooldown-seconds",
    "sleep-max-seconds",
    "pause",
    "pause-die-seconds",
    "min-share",
    "protect",
];

const REVIEW_ENV_KEYS: &[&str] = &["enabled", "max-active", "include-teams"];

pub(super) fn parse_request(
    pred: &mut Problems,
    vocabulary: Vocabulary,
    raw: Option<&Value>,
) -> Value {
    let mut out = default_request();
    let Some(raw) = raw.filter(|result| !result.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "request",
            &format!("expected a mapping with {}", REQUEST_KEYS.join(", ")),
        );

        return out;
    };

    pred.unknown_keys(raw, REQUEST_KEYS, "request");

    for key in ["enabled", "prompts"] {
        match def(raw, key) {
            None => {}
            Some(Value::Bool(second)) => put(&mut out, key, (*second).into()),
            Some(_) => pred.add(&format!("request.{key}"), "expected true or false"),
        }
    }

    match def(raw, "allow") {
        None => {}
        Some(Value::Array(entries)) => {
            let allowed: Vec<Value> = entries
                .iter()
                .enumerate()
                .filter_map(|(idx, entry)| allow_entry(pred, vocabulary, idx, entry))
                .collect();

            put(&mut out, "allow", Value::Array(allowed));
        }
        Some(_) => pred.add("request.allow", "expected a list of argv lists"),
    }

    put(
        &mut out,
        "env",
        json!(pred.string_list(raw, "env", "request").unwrap_or_default()),
    );
    let limits: [(&str, &str, f64); 6] = [
        ("max-pending", "maxPending", 10.0),
        ("expiry-seconds", "expirySeconds", 3600.0),
        ("timeout-seconds", "timeoutSeconds", 900.0),
        ("max-per-hour", "maxPerHour", 200.0),
        ("output-bytes", "outputBytes", 1_048_576.0),
        ("grant-hours", "grantHours", 168.0),
    ];

    for (key, field, max) in limits {
        if let Some(number) = pred.positive_int(raw, key, "request", Some(max)) {
            put(&mut out, field, number.into());
        }
    }

    if let Some(number) = pred.positive_int(raw, "prompt-timeout-seconds", "request", Some(3600.0))
    {
        put(&mut out, "promptTimeoutSeconds", number.into());
    }

    out
}

fn parse_machine(pred: &mut Problems, raw: Option<&Value>) -> Value {
    match block(
        pred,
        raw,
        "reclaim.machine",
        &format!(
            "expected false or a mapping with {}",
            MACHINE_KEYS.join(", ")
        ),
    ) {
        Block::Off => {
            let mut data = default_machine();
            put(&mut data, "enabled", false.into());

            data
        }
        Block::Default => default_machine(),
        Block::Map(raw) => {
            let path = "reclaim.machine";

            pred.unknown_keys(raw, MACHINE_KEYS, path);

            for key in ["enabled", "dry-run", "pause"] {
                check_bool(pred, raw, key, path);
            }

            let mut out = default_machine();
            put(&mut out, "enabled", not_false(raw, "enabled").into());
            put(
                &mut out,
                "dryRun",
                (raw.get("dry-run") == Some(&Value::Bool(true))).into(),
            );
            let steps: [(&str, &str, Option<f64>, bool); 11] = [
                ("cpu-limit", "cpuLimit", Some(100.0), true),
                ("memory-percent", "memoryPercent", Some(100.0), true),
                ("memory-critical", "memoryCritical", Some(100.0), true),
                ("swap-rate", "swapRate", None, true),
                ("psi-memory", "psiMemory", None, false),
                ("psi-cpu", "psiCpu", None, false),
                ("samples", "samples", None, true),
                ("clear-samples", "clearSamples", None, true),
                ("cooldown-seconds", "cooldownSeconds", None, true),
                ("sleep-max-seconds", "sleepMaxSeconds", None, true),
                ("pause-die-seconds", "pauseDieSeconds", None, false),
            ];

            for (key, field, max, positive) in &steps[..10] {
                let number = if *positive {
                    pred.positive_int(raw, key, path, *max)
                } else {
                    pred.whole_int(raw, key, path)
                };

                if let Some(number) = number {
                    put(&mut out, field, number.into());
                }
            }

            put(&mut out, "pause", not_false(raw, "pause").into());

            let (key, field, _, _) = steps[10];

            if let Some(number) = pred.whole_int(raw, key, path) {
                put(&mut out, field, number.into());
            }

            if let Some(number) = pred.positive_int(raw, "min-share", path, Some(100.0)) {
                put(&mut out, "minShare", number.into());
            }

            put(
                &mut out,
                "protect",
                json!(pred.string_list(raw, "protect", path).unwrap_or_default()),
            );

            out
        }
    }
}

pub(super) fn parse_reclaim(pred: &mut Problems, raw: Option<&Value>) -> Value {
    match block(
        pred,
        raw,
        "reclaim",
        &format!(
            "expected false or a mapping with {}",
            RECLAIM_KEYS.join(", ")
        ),
    ) {
        Block::Off => {
            let mut data = default_reclaim();
            put(&mut data, "enabled", false.into());

            data
        }
        Block::Default => default_reclaim(),
        Block::Map(raw) => {
            pred.unknown_keys(raw, RECLAIM_KEYS, "reclaim");
            check_bool(pred, raw, "enabled", "reclaim");
            let mut out = default_reclaim();
            put(&mut out, "enabled", not_false(raw, "enabled").into());

            for (key, field, max) in [
                ("cpu-percent", "cpuPercent", Some(100.0)),
                ("memory-percent", "memoryPercent", Some(100.0)),
                ("samples", "samples", None),
                ("grace-seconds", "graceSeconds", None),
            ] {
                if let Some(number) = pred.positive_int(raw, key, "reclaim", max) {
                    put(&mut out, field, number.into());
                }
            }

            put(&mut out, "machine", parse_machine(pred, raw.get("machine")));

            out
        }
    }
}

pub(super) fn parse_review_env(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let mut out = default_review_env();
    let Some(raw) = raw.filter(|result| !result.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "review-env",
            &format!("expected a mapping with {}", REVIEW_ENV_KEYS.join(", ")),
        );

        return out;
    };

    pred.unknown_keys(raw, REVIEW_ENV_KEYS, "review-env");
    check_bool(pred, raw, "enabled", "review-env");
    check_bool(pred, raw, "include-teams", "review-env");
    put(
        &mut out,
        "enabled",
        (raw.get("enabled") == Some(&Value::Bool(true))).into(),
    );

    if let Some(number) = pred.positive_int(raw, "max-active", "review-env", None) {
        put(&mut out, "maxActive", number.into());
    }

    put(
        &mut out,
        "includeTeams",
        (raw.get("include-teams") == Some(&Value::Bool(true))).into(),
    );

    out
}
