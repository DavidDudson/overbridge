use super::{
    Block, block, check_bool, default_gh_bulk, default_root, default_timeouts, not_false,
    regex_value,
};
use crate::js::{Obj, def, js_keys, put, stringify};
use crate::problems::Problems;
use serde_json::{Value, json};

const PRICE_KEYS: &[&str] = &[
    "input",
    "output",
    "cache-write-5m",
    "cache-write-1h",
    "cache-read",
];

const RUNNER_RATE_KEYS: &[&str] = &["usd-per-minute", "vcpus", "public-vcpus"];

const TIMEOUT_KEYS: &[&str] = &[
    "pass-seconds",
    "job-seconds",
    "refresh-seconds",
    "gh-seconds",
    "git-seconds",
    "query-seconds",
];

/// The keys something reads, which are all the next major accepts.
const TIMEOUT_KEYS_NEXT: &[&str] = &["refresh-seconds", "git-seconds"];

const PERF_KEYS: &[&str] = &[
    "idle-days",
    "live-export",
    "usage-interval-seconds",
    "work-types",
];

const GH_BULK_KEYS: &[&str] = &[
    "enabled",
    "meta-ttl-seconds",
    "meta-stale-seconds",
    "state-ttl-seconds",
    "state-settled-ttl-seconds",
    "search-ttl-seconds",
    "missing-ttl-seconds",
    "immutable-ttl-seconds",
    "low-remaining",
    "max-entries",
    "nudge",
    "window-seconds",
];

const GUARD_KEYS: &[&str] = &[
    "read-paths",
    "read-root-config",
    "local-dirs",
    "deny",
    "require-check",
    "require-check-scripts",
    "browser-mcp",
    "lone-poll",
];

const LONE_POLL_MODES: &[&str] = &["off", "record", "refuse"];

pub(super) fn parse_prices(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let Some(raw) = raw.filter(|result| !result.is_null()) else {
        return json!({});
    };
    let Value::Object(raw) = raw else {
        pred.add("prices", "expected a mapping of model name to { input, output, cache-write-5m, cache-write-1h, cache-read }");

        return json!({});
    };
    let mut out = Obj::new();

    for model in js_keys(raw) {
        let at = format!("prices.{model}");
        let Value::Object(entry) = &raw[model.as_str()] else {
            pred.add(&at, "expected a mapping with input, output and optionally cache-write-5m, cache-write-1h, cache-read (USD per million tokens)");

            continue;
        };

        pred.unknown_keys(entry, PRICE_KEYS, &at);
        let mut num = |key: &str, required: bool| -> Option<Value> {
            let found = def(entry, key);

            if found.is_none() && required {
                pred.add(&format!("{at}.{key}"), "required");
            }
            let val = found?;

            if val.as_f64().is_some_and(|func| func >= 0.0) {
                Some(val.clone())
            } else {
                pred.add(
                    &format!("{at}.{key}"),
                    &format!(
                        "expected a price in USD per million tokens, 0 or more (got {})",
                        stringify(val)
                    ),
                );

                None
            }
        };
        let input = num("input", true);
        let output = num("output", true);
        let short_write = num("cache-write-5m", false);
        let long_write = num("cache-write-1h", false);
        let read = num("cache-read", false);
        let (Some(input), Some(output)) = (input, output) else {
            continue;
        };
        let mut price = Obj::new();
        price.insert("input".into(), input);
        price.insert("output".into(), output);

        for (key, val) in [
            ("cacheWrite5m", short_write),
            ("cacheWrite1h", long_write),
            ("cacheRead", read),
        ] {
            if let Some(val) = val {
                price.insert(key.into(), val);
            }
        }

        out.insert(model.clone(), Value::Object(price));
    }

    Value::Object(out)
}

/// `runner-rates`, keyed by runner label. `ob-history` holds the built-in rates these replace.
pub(super) fn parse_runner_rates(pred: &mut Problems, raw: &Value) -> Value {
    const SHAPE: &str = "expected a mapping with usd-per-minute, vcpus and optionally public-vcpus";
    let Value::Object(raw) = raw else {
        pred.add(
            "runner-rates",
            "expected a mapping of runner label to { usd-per-minute, vcpus, public-vcpus }",
        );

        return json!({});
    };
    let mut out = Obj::new();

    for label in js_keys(raw) {
        let at = format!("runner-rates.{label}");
        let Value::Object(entry) = &raw[label.as_str()] else {
            pred.add(&at, SHAPE);

            continue;
        };

        pred.unknown_keys(entry, RUNNER_RATE_KEYS, &at);
        let usd =
            def(entry, "usd-per-minute").filter(|val| val.as_f64().is_some_and(|usd| usd >= 0.0));

        if usd.is_none() {
            pred.add(
                &format!("{at}.usd-per-minute"),
                "expected USD per minute, 0 or more",
            );
        }
        let mut vcpus = |key: &str, required: bool| -> Option<Value> {
            let found = def(entry, key);
            let valid = found.filter(|val| {
                val.as_u64()
                    .is_some_and(|count| count >= 1 && u32::try_from(count).is_ok())
            });

            if valid.is_none() && (required || found.is_some()) {
                pred.add(
                    &format!("{at}.{key}"),
                    "expected a whole number of vCPUs, 1 or more",
                );
            }

            valid.cloned()
        };
        let private = vcpus("vcpus", true);
        let public = vcpus("public-vcpus", false);
        let (Some(usd), Some(private)) = (usd, private) else {
            continue;
        };
        let mut rate = Obj::new();
        rate.insert("usdPerMinute".into(), usd.clone());
        rate.insert("vcpus".into(), private);

        if let Some(public) = public {
            rate.insert("publicVcpus".into(), public);
        }

        out.insert(label.clone(), Value::Object(rate));
    }

    Value::Object(out)
}

pub(super) fn parse_timeouts(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let Some(raw) = raw.filter(|result| !result.is_null()) else {
        return default_timeouts();
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "timeouts",
            &format!("expected a mapping with {}", TIMEOUT_KEYS.join(", ")),
        );

        return default_timeouts();
    };

    let keys = if pred.next_major {
        TIMEOUT_KEYS_NEXT
    } else {
        TIMEOUT_KEYS
    };
    pred.unknown_keys(raw, keys, "timeouts");
    let mut out = default_timeouts();

    for kind in ["pass", "job", "refresh", "gh", "git", "query"] {
        if let Some(number) =
            pred.positive_int(raw, &format!("{kind}-seconds"), "timeouts", Some(3600.0))
        {
            put(&mut out, kind, number.into());
        }
    }

    out
}

pub(super) fn parse_gh_bulk(pred: &mut Problems, raw: Option<&Value>) -> Value {
    match block(
        pred,
        raw,
        "gh-bulk",
        &format!(
            "expected false or a mapping with {}",
            GH_BULK_KEYS.join(", ")
        ),
    ) {
        Block::Off => {
            let mut data = default_gh_bulk();
            put(&mut data, "enabled", false.into());
            put(&mut data, "nudge", false.into());

            data
        }
        Block::Default => default_gh_bulk(),
        Block::Map(raw) => {
            pred.unknown_keys(raw, GH_BULK_KEYS, "gh-bulk");

            for key in ["enabled", "nudge"] {
                check_bool(pred, raw, key, "gh-bulk");
            }

            let mut out = default_gh_bulk();
            put(&mut out, "enabled", not_false(raw, "enabled").into());
            let fields: [(&str, &str, bool); 10] = [
                ("meta-ttl-seconds", "metaTtlSeconds", true),
                ("meta-stale-seconds", "metaStaleSeconds", false),
                ("state-ttl-seconds", "stateTtlSeconds", false),
                ("state-settled-ttl-seconds", "stateSettledTtlSeconds", false),
                ("search-ttl-seconds", "searchTtlSeconds", false),
                ("missing-ttl-seconds", "missingTtlSeconds", false),
                ("immutable-ttl-seconds", "immutableTtlSeconds", false),
                ("low-remaining", "lowRemaining", false),
                ("max-entries", "maxEntries", true),
                ("window-seconds", "windowSeconds", true),
            ];

            for (key, field, positive) in fields {
                let number = if positive {
                    pred.positive_int(raw, key, "gh-bulk", None)
                } else {
                    pred.whole_int(raw, key, "gh-bulk")
                };

                if let Some(number) = number {
                    put(&mut out, field, number.into());
                }
            }

            put(&mut out, "nudge", not_false(raw, "nudge").into());

            out
        }
    }
}

pub(super) fn parse_perf(pred: &mut Problems, raw: &Obj) -> Value {
    let mut out = json!({ "idleDays": 7, "liveExport": true, "usageIntervalSeconds": 60 });
    let Some(perf) = def(raw, "perf") else {
        return out;
    };
    let Value::Object(perf) = perf else {
        pred.add(
            "perf",
            &format!("expected a mapping with {}", PERF_KEYS.join(", ")),
        );

        return out;
    };

    pred.unknown_keys(perf, PERF_KEYS, "perf");
    put(
        &mut out,
        "idleDays",
        pred.positive_int(perf, "idle-days", "perf", None)
            .unwrap_or(7)
            .into(),
    );
    put(
        &mut out,
        "liveExport",
        not_false(perf, "live-export").into(),
    );
    put(
        &mut out,
        "usageIntervalSeconds",
        pred.positive_int(perf, "usage-interval-seconds", "perf", None)
            .unwrap_or(60)
            .into(),
    );
    if let Some(types) = work_types(pred, perf) {
        put(&mut out, "workTypes", types);
    }

    out
}

/// `perf.work-types`: the item labels that name each work type.
fn work_types(pred: &mut Problems, perf: &Obj) -> Option<Value> {
    let Value::Object(types) = def(perf, "work-types")? else {
        pred.add(
            "perf.work-types",
            "expected a mapping of work type to a list of labels",
        );

        return None;
    };
    let types = types
        .keys()
        .filter_map(|kind| {
            let labels = pred.string_list(types, kind, "perf.work-types")?;

            Some((kind.clone(), json!(labels)))
        })
        .collect::<Obj>();

    Some(Value::Object(types))
}

/// Written only when set. An entry is a folder below the home folder, never the home folder itself.
fn check_local_dirs(pred: &mut Problems, guard: &Obj, out: &mut Value) {
    let Some(dirs) = pred.string_list(guard, "local-dirs", "guard") else {
        return;
    };
    let below_home = |dir: &String| {
        dir.strip_prefix("~/").is_some_and(|rest| {
            let mut parts = rest.split('/').filter(|part| !part.is_empty()).peekable();

            parts.peek().is_some() && parts.all(|part| part != "." && part != "..")
        })
    };

    if dirs.iter().all(below_home) {
        put(out, "localDirs", json!(dirs));
    } else {
        pred.add(
            "guard.local-dirs",
            "expected folders below the home folder, as ~/<folder>",
        );
    }
}

pub(super) fn parse_guard(pred: &mut Problems, raw: &Obj) -> Value {
    let mut out = default_root().remove("guard").unwrap_or_default();
    let Some(guard) = def(raw, "guard") else {
        return out;
    };
    let Value::Object(guard) = guard else {
        pred.add("guard", "expected a mapping with read-paths and deny");

        return out;
    };

    pred.unknown_keys(guard, GUARD_KEYS, "guard");
    put(
        &mut out,
        "readPaths",
        json!(
            pred.string_list(guard, "read-paths", "guard")
                .unwrap_or_default()
        ),
    );
    check_local_dirs(pred, guard, &mut out);
    check_bool(pred, guard, "read-root-config", "guard");
    put(
        &mut out,
        "readRootConfig",
        not_false(guard, "read-root-config").into(),
    );

    check_bool(pred, guard, "browser-mcp", "guard");
    put(
        &mut out,
        "browserMcp",
        (def(guard, "browser-mcp") == Some(&Value::Bool(true))).into(),
    );

    match def(guard, "lone-poll").map(Value::as_str) {
        None | Some(Some("off")) => {}
        Some(Some(mode)) if LONE_POLL_MODES.contains(&mode) => {
            put(&mut out, "lonePoll", mode.into());
        }
        Some(_) => pred.add("guard.lone-poll", "expected off, record or refuse"),
    }

    if let Some(list) = pred.string_list(guard, "require-check", "guard") {
        put(&mut out, "requireCheck", json!(list));
    }

    if let Some(list) = pred.string_list(guard, "require-check-scripts", "guard") {
        put(&mut out, "requireCheckScripts", json!(list));
    }

    match def(guard, "deny") {
        None => {}
        Some(Value::Array(rules)) => {
            let mut deny = Vec::new();

            for (idx, rule) in rules.iter().enumerate() {
                let at = format!("guard.deny[{idx}]");
                let Value::Object(rule) = rule else {
                    pred.add(&at, "expected a mapping with pattern and reason");

                    continue;
                };

                pred.unknown_keys(rule, &["pattern", "reason"], &at);
                let source = pred.string(rule, "pattern", &at, true);
                let reason = pred.string(rule, "reason", &at, true);
                let (Some(source), Some(reason)) = (source, reason) else {
                    continue;
                };

                if pred.pattern_ok(&source) {
                    deny.push(json!({ "pattern": regex_value(&source, ""), "reason": reason }));
                }
            }

            put(&mut out, "deny", Value::Array(deny));
        }
        Some(_) => pred.add("guard.deny", "expected a list of { pattern, reason }"),
    }

    out
}

#[cfg(test)]
mod tests {
    use super::{Problems, parse_runner_rates, parse_timeouts};
    use serde_json::json;

    #[test]
    fn a_runner_rate_keeps_valid_entries_and_reports_the_rest() {
        let raw = json!({
            "big": { "usd-per-minute": 0.5, "vcpus": 8, "public-vcpus": 16 },
            "no-price": { "vcpus": 2 },
            "half-a-cpu": { "usd-per-minute": 1, "vcpus": 0.5 },
        });
        let mut pred = Problems::new(false);

        let got = parse_runner_rates(&mut pred, &raw);

        assert_eq!(
            got,
            json!({ "big": { "usdPerMinute": 0.5, "vcpus": 8, "publicVcpus": 16 } })
        );
        assert_eq!(pred.list.len(), 2, "{:?}", pred.list);
    }

    #[test]
    fn only_the_next_major_refuses_a_timeout_nothing_reads() {
        let raw =
            json!({ "pass-seconds": 5, "job-seconds": 5, "gh-seconds": 5, "query-seconds": 5 });

        for (next_major, want) in [(false, 0), (true, 4)] {
            let mut pred = Problems::new(false);
            pred.next_major = next_major;
            parse_timeouts(&mut pred, Some(&raw));

            assert_eq!(pred.list.len(), want, "next_major {next_major}");
        }
    }
}
