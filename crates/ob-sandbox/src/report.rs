//! Reading the events back: the `overbridge sandbox` command's `summary`, `events` and `suggest` views.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use serde_json::{Value, json};

/// The arguments were not one of the command's forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage;

impl std::fmt::Display for Usage {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(USAGE)
    }
}

const USAGE: &str = "usage: overbridge sandbox [summary|events|suggest] [--ws <name>] [--kind net|localhost|fs|exec|tool] [--hours <n>] [--limit <n>] [--min <n>] [--json]";

/// The folder of the event files under the meta folder.
#[must_use]
pub(crate) fn dir(meta: &Path) -> std::path::PathBuf {
    meta.join("sandbox")
}

/// Which events a view reads.
#[derive(Debug, Clone, Default)]
pub(crate) struct Filter {
    pub ws: Option<String>,
    pub kind: Option<String>,
    /// Only events this recent, in hours.
    pub hours: Option<f64>,
}

fn at_of(event: &Value) -> u64 {
    event.get("at").and_then(Value::as_u64).unwrap_or(0)
}

fn field<'a>(event: &'a Value, key: &str) -> &'a str {
    event.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The events under `<meta>/sandbox` that pass `filter`, oldest first. An unreadable file or line is skipped.
#[must_use]
pub(crate) fn read(meta: &Path, filter: &Filter, now_ms: u64) -> Vec<Value> {
    let Ok(entries) = fs::read_dir(dir(meta)) else {
        return Vec::new();
    };
    let since = filter
        .hours
        .map(|hours| now_ms.saturating_sub(hours_ms(hours)));
    let mut out: Vec<Value> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl"))
        .filter_map(|entry| fs::read_to_string(entry.path()).ok())
        .flat_map(|text| {
            text.lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .collect::<Vec<_>>()
        })
        .filter(|event| field(event, "kind") == "sandbox")
        .filter(|event| {
            filter
                .ws
                .as_deref()
                .is_none_or(|ws| field(event, "ws") == ws)
        })
        .filter(|event| {
            filter
                .kind
                .as_deref()
                .is_none_or(|kind| field(event, "class") == kind)
        })
        .filter(|event| since.is_none_or(|from| at_of(event) >= from))
        .collect();

    out.sort_by_key(at_of);
    out
}

fn hours_ms(hours: f64) -> u64 {
    let ms = (hours * 3_600_000.0).round();

    if ms.is_finite() && ms >= 0.0 {
        format!("{ms:.0}").parse().unwrap_or(0)
    } else {
        0
    }
}

/// One line of the summary: the same verdict for the same target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub class: String,
    pub target: String,
    pub verdict: String,
    pub rule: String,
    pub count: usize,
    pub workspaces: BTreeSet<String>,
    pub programs: BTreeSet<String>,
    pub last: u64,
}

/// Group `events` by class, target, verdict and rule; most frequent first, then by target.
#[must_use]
pub(crate) fn fold(events: &[Value]) -> Vec<Row> {
    let mut map: BTreeMap<(String, String, String, String), Row> = BTreeMap::new();

    for event in events {
        let key = (
            field(event, "class").to_owned(),
            field(event, "target").to_owned(),
            field(event, "verdict").to_owned(),
            field(event, "rule").to_owned(),
        );
        let row = map.entry(key.clone()).or_insert_with(|| Row {
            class: key.0,
            target: key.1,
            verdict: key.2,
            rule: key.3,
            count: 0,
            workspaces: BTreeSet::new(),
            programs: BTreeSet::new(),
            last: 0,
        });

        row.count = row.count.saturating_add(1);
        row.last = row.last.max(at_of(event));
        row.workspaces.insert(field(event, "ws").to_owned());

        if !field(event, "program").is_empty() {
            row.programs.insert(field(event, "program").to_owned());
        }
    }

    let mut rows: Vec<Row> = map.into_values().collect();

    rows.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.target.cmp(&right.target))
    });
    rows
}

fn age(now: u64, then: u64) -> String {
    let secs = now.saturating_sub(then) / 1000;

    match secs {
        0..=59 => format!("{secs}s ago"),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

/// The summary as text: how often each would-prompt or would-block target was reached, and by whom.
#[must_use]
pub(crate) fn summary_text(rows: &[Row], now: u64) -> String {
    if rows.is_empty() {
        return "no sandbox events\n".to_owned();
    }

    let mut out = String::from(
        "count  verdict       class      target  (rule; workspaces; programs; last)\n",
    );

    for row in rows {
        let programs: Vec<&str> = row.programs.iter().map(String::as_str).collect();
        let workspaces: Vec<&str> = row.workspaces.iter().map(String::as_str).collect();

        writeln!(
            out,
            "{:>5}  {:<12}  {:<9}  {}  ({}; {}; {}; {})",
            row.count,
            row.verdict,
            row.class,
            row.target,
            row.rule,
            workspaces.join(","),
            if programs.is_empty() {
                "-".to_owned()
            } else {
                programs.join(",")
            },
            age(now, row.last),
        )
        .unwrap_or_default();
    }

    out
}

/// `rules:` entries that would allow the `min`-or-more most frequent would-prompt targets: for the user to review, never applied.
#[must_use]
pub(crate) fn suggest_text(rows: &[Row], min: usize) -> String {
    let mut out = String::new();

    for row in rows
        .iter()
        .filter(|row| row.verdict == "would-prompt" && row.count >= min)
    {
        let id: String = format!("allow-{}-{}", row.class, row.target)
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
            .collect();

        writeln!(
            out,
            "- {{ id: {id}, kind: {}, match: [\"{}\"], action: allow }}  # {}x in {}",
            row.class,
            row.target,
            row.count,
            row.workspaces
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(","),
        )
        .unwrap_or_default();
    }

    if out.is_empty() {
        "nothing to suggest\n".to_owned()
    } else {
        format!(
            "# add under sandbox.rules in the root config.yml (for example through `overbridge guard propose`)\n{out}"
        )
    }
}

fn events_text(events: &[Value], limit: usize, now: u64) -> String {
    let mut out = String::new();

    for event in events.iter().rev().take(limit) {
        writeln!(
            out,
            "{}  {}  {}  {}  {} {}  [{}] {}",
            age(now, at_of(event)),
            field(event, "ws"),
            field(event, "verdict"),
            field(event, "tool"),
            field(event, "class"),
            field(event, "target"),
            field(event, "rule"),
            field(event, "reason"),
        )
        .unwrap_or_default();
    }

    if out.is_empty() {
        "no sandbox events\n".to_owned()
    } else {
        out
    }
}

fn number(args: &[&str], flag: &str) -> Result<Option<f64>, Usage> {
    args.iter()
        .position(|arg| *arg == flag)
        .map(|at| {
            args.get(at.saturating_add(1))
                .and_then(|text| text.parse::<f64>().ok())
                .filter(|value| value.is_finite() && *value > 0.0)
                .ok_or(Usage)
        })
        .transpose()
}

fn text_of(args: &[&str], flag: &str) -> Result<Option<String>, Usage> {
    args.iter()
        .position(|arg| *arg == flag)
        .map(|at| {
            args.get(at.saturating_add(1))
                .map(|text| (*text).to_owned())
                .ok_or(Usage)
        })
        .transpose()
}

fn whole(value: f64) -> usize {
    format!("{value:.0}").parse().unwrap_or(0)
}

/// `overbridge sandbox <args>` over the events under `meta`.
///
/// # Errors
/// The usage line when the arguments are not one of its forms.
pub fn run(meta: &Path, args: &[&str], now_ms: u64) -> Result<String, Usage> {
    let (sub, rest) = match args.split_first() {
        Some((first, rest)) if !first.starts_with('-') => (*first, rest),
        _ => ("summary", args),
    };
    let known = ["--ws", "--kind", "--hours", "--limit", "--min"];
    let mut skip = false;

    for arg in rest {
        if skip {
            skip = false;
        } else if known.contains(arg) {
            skip = true;
        } else if *arg != "--json" {
            return Err(Usage);
        }
    }

    let filter = Filter {
        ws: text_of(rest, "--ws")?,
        kind: text_of(rest, "--kind")?,
        hours: number(rest, "--hours")?,
    };
    let limit = number(rest, "--limit")?.map_or(50, whole);
    let min = number(rest, "--min")?.map_or(3, whole);
    let json_out = rest.contains(&"--json");
    let events = read(meta, &filter, now_ms);

    match sub {
        "summary" if json_out => Ok(format!("{}\n", rows_json(&fold(&events)))),
        "summary" => Ok(summary_text(&fold(&events), now_ms)),
        "events" if json_out => Ok(format!(
            "{}\n",
            Value::Array(events.iter().rev().take(limit).cloned().collect::<Vec<_>>())
        )),
        "events" => Ok(events_text(&events, limit, now_ms)),
        "suggest" => Ok(suggest_text(&fold(&events), min)),
        _ => Err(Usage),
    }
}

fn rows_json(rows: &[Row]) -> Value {
    Value::Array(
        rows.iter()
            .map(|row| {
                json!({
                    "class": row.class, "target": row.target, "verdict": row.verdict, "rule": row.rule,
                    "count": row.count, "workspaces": row.workspaces, "programs": row.programs, "last": row.last,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn event(ws: &str, class: &str, target: &str, at: u64) -> String {
        format!(
            r#"{{"kind":"sandbox","at":{at},"ws":"{ws}","class":"{class}","target":"{target}","verdict":"would-prompt","rule":"{class}","tool":"Bash","program":"curl","reason":"r"}}"#
        )
    }

    fn store() -> tempfile::TempDir {
        let meta = tempfile::tempdir().unwrap();
        let folder = dir(meta.path());

        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("a.jsonl"),
            [
                event("a", "net", "example.com", 1_000),
                event("a", "net", "example.com", 2_000),
                "not json".to_owned(),
            ]
            .join("\n"),
        )
        .unwrap();
        fs::write(
            folder.join("b.jsonl"),
            event("b", "fs", "/etc/hosts", 3_000),
        )
        .unwrap();
        meta
    }

    #[test]
    fn the_summary_groups_by_target_most_frequent_first() {
        let meta = store();
        let got = run(meta.path(), &[], 62_000).unwrap();

        assert_eq!(
            got,
            "count  verdict       class      target  (rule; workspaces; programs; last)\n    2  would-prompt  net        example.com  (net; a; curl; 1m ago)\n    1  would-prompt  fs         /etc/hosts  (fs; b; curl; 59s ago)\n"
        );
    }

    #[test]
    fn filters_narrow_the_events_and_suggest_lists_allow_rules_past_the_minimum() {
        let meta = store();

        assert_eq!(
            run(meta.path(), &["events", "--ws", "b", "--limit", "5"], 4_000).unwrap(),
            "1s ago  b  would-prompt  Bash  fs /etc/hosts  [fs] r\n"
        );
        assert_eq!(
            run(meta.path(), &["suggest", "--min", "2"], 5_000).unwrap(),
            "# add under sandbox.rules in the root config.yml (for example through `overbridge guard propose`)\n- { id: allow-net-example-com, kind: net, match: [\"example.com\"], action: allow }  # 2x in a\n"
        );
        assert_eq!(run(meta.path(), &["summary", "--bogus"], 0), Err(Usage));
        assert_eq!(
            run(meta.path(), &["summary", "--hours", "0.0001"], 3_000_000).unwrap(),
            "no sandbox events\n"
        );
    }
}
