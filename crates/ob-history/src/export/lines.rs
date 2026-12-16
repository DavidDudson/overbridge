//! The `reviewer`, `usage`, `machine`, `limit` and `review` lines of the export.

use super::*;

pub(super) fn reviewer_lines(ws: &[(&str, Vec<&Record>)], prices: Option<&Prices>) -> Vec<Value> {
    let panels: Vec<(String, Value)> = ws
        .iter()
        .flat_map(|(name, records)| reviews::panels_of(name, records, prices))
        .collect();
    review_report::reviewer_rows(&panels)
        .iter()
        .map(|m| {
            let found = |k: &str| {
                m.get("found")
                    .and_then(|f| f.get(k))
                    .cloned()
                    .unwrap_or(Value::Null)
            };
            let mut out = Map::new();
            let mut put = |k: &str, v: Value| {
                out.insert(k.to_owned(), v);
            };
            let get = |k: &str| m.get(k).cloned().unwrap_or(Value::Null);
            put("name", get("name"));
            put("runs", get("runs"));
            put("failed", get("failed"));
            put("skipped", get("skipped"));
            put("skipped_rate", get("skippedRate"));
            put("total_ms", get("totalMs"));
            put("found", get("foundTotal"));
            put("found_change_requested", found("changeRequested"));
            put("found_nit", found("nit"));
            put("found_future", found("future"));
            put("kept", get("kept"));
            put("useful", get("useful"));
            put("hit_rate", get("hitRate"));
            for (to, from) in [
                ("median_ms", "medianMs"),
                ("p95_ms", "p95Ms"),
                ("fixed_rate", "fixedRate"),
                ("duplicate_rate", "duplicateRate"),
                ("useful_per_minute", "usefulPerMin"),
                ("useful_per_usd", "usefulPerUsd"),
                ("cost_usd", "costUsd"),
                ("verdict", "verdict"),
            ] {
                if let Some(v) = m.get(from) {
                    put(to, v.clone());
                }
            }
            json!({"reviewer": Value::Object(out)})
        })
        .collect()
}

/// `Math.round(n * 100) / 100`.
pub(super) fn round2(n: f64) -> f64 {
    js_round(n * 100.0) / 100.0
}

pub(super) fn stat(s: Option<&Value>) -> Value {
    let get = |k: &str| {
        s.and_then(|s| number(s, k))
            .map_or(Value::Null, |n| num(round2(n)))
    };
    json!({"avg": get("avg"), "p95": get("p95"), "max": get("max")})
}

/// `usageExportLines`: a `usage` line per workspace with samples, the `machine` line, a `limit` line per window.
pub(super) fn usage_lines(
    series: &Series,
    now: f64,
    since: Option<f64>,
    gap_ms: f64,
) -> Vec<Value> {
    let from = since.unwrap_or(0.0);
    let mut out = Vec::new();

    let mut rows: Vec<Value> = series::usage_rows(series, from, now, gap_ms)
        .as_array()
        .cloned()
        .unwrap_or_default();
    rows.sort_by(|a, b| {
        locale_cmp(
            field(a, "ws").unwrap_or_default(),
            field(b, "ws").unwrap_or_default(),
        )
    });
    for r in &rows {
        out.push(json!({"usage": {
            "workspace": r.get("ws"),
            "samples": r.get("samples"),
            "covered_ms": r.get("coveredMs"),
            "memory_kb": stat(r.get("memKb")),
            "cpu_percent": stat(r.get("cpu")),
            "processes_max": r.get("procsMax"),
            "last_seen": iso(number(r, "lastAt").unwrap_or(0.0)),
        }}));
    }

    if let Some(view) = series::machine_view(series, from, now, gap_ms)
        && let Some(s) = view.get("stats")
    {
        let mut m = Map::new();
        let mut put = |k: &str, v: Value| {
            m.insert(k.to_owned(), v);
        };
        let get = |k: &str| s.get(k).cloned().unwrap_or(Value::Null);
        put("samples", get("samples"));
        put("covered_ms", get("coveredMs"));
        put("pressure_ms", get("pressureMs"));
        if s.get("cpu").is_some() {
            put("cpu_percent", stat(s.get("cpu")));
        }
        if s.get("load1").is_some() {
            put("load1", stat(s.get("load1")));
        }
        put("memory_used_percent", stat(s.get("memUsedPercent")));
        put("swap_used_percent", stat(s.get("swapUsedPercent")));
        put("memory_available_min_kb", get("memAvailMinKb"));
        let last = s.get("last").unwrap_or(&Value::Null);
        put(
            "memory_total_kb",
            last.get("memTotalKb").cloned().unwrap_or(Value::Null),
        );
        put(
            "last_seen",
            Value::String(iso(number(last, "at").unwrap_or(0.0))),
        );
        out.push(json!({"machine": Value::Object(m)}));
    }

    for (weekly, name) in [(false, "session"), (true, "weekly")] {
        let Some(s) = series::export_limit(series, weekly, from, now, gap_ms) else {
            continue;
        };
        let last = s.get("last").unwrap_or(&Value::Null);
        let mut m = Map::new();
        let mut put = |k: &str, v: Value| {
            m.insert(k.to_owned(), v);
        };
        let get = |k: &str| s.get(k).cloned().unwrap_or(Value::Null);
        put("window", text(name));
        put("samples", get("samples"));
        put("covered_ms", get("coveredMs"));
        put("percent_used", stat(s.get("pct")));
        put(
            "current_percent",
            last.get("pct").cloned().unwrap_or(Value::Null),
        );
        put(
            "resets_at",
            Value::String(iso(number(last, "resetsAt").unwrap_or(0.0) * 1000.0)),
        );
        put("windows", get("windows"));
        for (to, from_key) in [
            ("burn_percent_per_hour", "burnPerHour"),
            ("hours_to_limit", "hoursToLimit"),
            ("projected_percent_at_reset", "projectedPct"),
        ] {
            if let Some(v) = s.get(from_key) {
                put(to, v.clone());
            }
        }
        put("hits_limit", get("hitsLimit"));
        put(
            "last_seen",
            Value::String(iso(number(last, "at").unwrap_or(0.0))),
        );
        out.push(json!({"limit": Value::Object(m)}));
    }
    out
}

pub(super) fn review_lines(ws: &str, records: &[&Record], prices: Option<&Prices>) -> Vec<Value> {
    reviews::enriched(records, prices)
        .into_iter()
        .map(|rec| {
            let mut m = Map::new();
            m.insert("workspace".to_owned(), text(ws));
            m.insert(
                "time".to_owned(),
                Value::String(iso(number(&rec, "at").unwrap_or(0.0))),
            );
            if let Value::Object(map) = rec {
                for (k, v) in map {
                    if k != "kind" && k != "at" {
                        m.insert(k, v);
                    }
                }
            }
            json!({"review": Value::Object(m)})
        })
        .collect()
}
