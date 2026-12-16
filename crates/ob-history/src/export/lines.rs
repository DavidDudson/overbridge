//! The `reviewer`, `usage`, `machine`, `limit` and `review` lines of the export.

use super::*;

pub(super) fn reviewer_lines(ws: &[(&str, Vec<&Record>)], prices: Option<&Prices>) -> Vec<Value> {
    let panels: Vec<(String, Value)> = ws
        .iter()
        .flat_map(|(name, records)| reviews::panels_of(name, records, prices))
        .collect();
    review_report::reviewer_rows(&panels)
        .iter()
        .map(|table| {
            let found = |key_x: &str| {
                table
                    .get("found")
                    .and_then(|file| file.get(key_x))
                    .cloned()
                    .unwrap_or(Value::Null)
            };
            let mut out = Map::new();
            let mut put = |key_x: &str, val: Value| {
                out.insert(key_x.to_owned(), val);
            };
            let get = |key_x: &str| table.get(key_x).cloned().unwrap_or(Value::Null);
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
                if let Some(val) = table.get(from) {
                    put(to, val.clone());
                }
            }
            json!({"reviewer": Value::Object(out)})
        })
        .collect()
}

/// `Math.round(n * 100) / 100`.
pub(super) fn round2(total: f64) -> f64 {
    js_round(total * 100.0) / 100.0
}

pub(super) fn stat(string: Option<&Value>) -> Value {
    let get = |key_x: &str| {
        string
            .and_then(|string| number(string, key_x))
            .map_or(Value::Null, |total| num(round2(total)))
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
    rows.sort_by(|left, second| {
        locale_cmp(
            field(left, "ws").unwrap_or_default(),
            field(second, "ws").unwrap_or_default(),
        )
    });
    for row in &rows {
        out.push(json!({"usage": {
            "workspace": row.get("ws"),
            "samples": row.get("samples"),
            "covered_ms": row.get("coveredMs"),
            "memory_kb": stat(row.get("memKb")),
            "cpu_percent": stat(row.get("cpu")),
            "processes_max": row.get("procsMax"),
            "last_seen": iso(number(row, "lastAt").unwrap_or(0.0)),
        }}));
    }

    if let Some(view) = series::machine_view(series, from, now, gap_ms)
        && let Some(string) = view.get("stats")
    {
        let mut table = Map::new();
        let mut put = |key_x: &str, val: Value| {
            table.insert(key_x.to_owned(), val);
        };
        let get = |key_x: &str| string.get(key_x).cloned().unwrap_or(Value::Null);
        put("samples", get("samples"));
        put("covered_ms", get("coveredMs"));
        put("pressure_ms", get("pressureMs"));
        if string.get("cpu").is_some() {
            put("cpu_percent", stat(string.get("cpu")));
        }
        if string.get("load1").is_some() {
            put("load1", stat(string.get("load1")));
        }
        put("memory_used_percent", stat(string.get("memUsedPercent")));
        put("swap_used_percent", stat(string.get("swapUsedPercent")));
        put("memory_available_min_kb", get("memAvailMinKb"));
        let last = string.get("last").unwrap_or(&Value::Null);
        put(
            "memory_total_kb",
            last.get("memTotalKb").cloned().unwrap_or(Value::Null),
        );
        put(
            "last_seen",
            Value::String(iso(number(last, "at").unwrap_or(0.0))),
        );
        out.push(json!({"machine": Value::Object(table)}));
    }

    for (weekly, name) in [(false, "session"), (true, "weekly")] {
        let Some(string) = series::export_limit(series, weekly, from, now, gap_ms) else {
            continue;
        };
        let last = string.get("last").unwrap_or(&Value::Null);
        let mut table = Map::new();
        let mut put = |key_x: &str, val: Value| {
            table.insert(key_x.to_owned(), val);
        };
        let get = |key_x: &str| string.get(key_x).cloned().unwrap_or(Value::Null);
        put("window", text(name));
        put("samples", get("samples"));
        put("covered_ms", get("coveredMs"));
        put("percent_used", stat(string.get("pct")));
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
            if let Some(val) = string.get(from_key) {
                put(to, val.clone());
            }
        }
        put("hits_limit", get("hitsLimit"));
        put(
            "last_seen",
            Value::String(iso(number(last, "at").unwrap_or(0.0))),
        );
        out.push(json!({"limit": Value::Object(table)}));
    }
    out
}

pub(super) fn review_lines(ws: &str, records: &[&Record], prices: Option<&Prices>) -> Vec<Value> {
    reviews::enriched(records, prices)
        .into_iter()
        .map(|rec| review_line(ws, rec))
        .collect()
}

fn review_line(ws: &str, rec: Value) -> Value {
    let mut table = Map::new();
    table.insert("workspace".to_owned(), text(ws));
    table.insert(
        "time".to_owned(),
        Value::String(iso(number(&rec, "at").unwrap_or(0.0))),
    );
    let Value::Object(map) = rec else {
        return json!({"review": Value::Object(table)});
    };
    for (key_x, val) in map
        .into_iter()
        .filter(|(key_x, _)| key_x != "kind" && key_x != "at")
    {
        table.insert(key_x, val);
    }
    json!({"review": Value::Object(table)})
}
