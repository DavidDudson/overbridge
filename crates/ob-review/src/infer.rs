//! What a later panel says about an earlier same-branch panel's findings: which came before, which change
//! requests are undecided and whether their lines changed.
//!
//! Pure over history records and a unified diff.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use ob_shellview::js;
use regress::Regex;
use serde_json::Value;

use super::aggregate::{LINE_WINDOW, Severity};

/// A previous panel older than this is not settled by a later one.
pub(super) const INFER_MAX_AGE_MS: u64 = 3 * 24 * 60 * 60 * 1000;

/// The old-side lines one hunk covers, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) start: i64,
    pub(super) end: i64,
}

/// The panel being recorded.
pub(super) struct Current<'a> {
    pub(super) run: &'a str,
    pub(super) tree: &'a str,
    pub(super) repo: Option<&'a str>,
    pub(super) branch: Option<&'a str>,
}

/// A change request nobody has decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pending {
    pub(super) id: String,
    pub(super) file: String,
    pub(super) line: Option<i64>,
}

/// The changed spans per old path, in the order the diff first names each file.
pub(super) type Ranges = Vec<(String, Vec<Span>)>;

static HUNK: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"^@@ -(\d+)(?:,(\d+))? \+\d+(?:,\d+)? @@", ""));

fn text<'a>(record: &'a Value, key: &str) -> Option<&'a str> {
    record.get(key).and_then(Value::as_str)
}

/// A panel that reviewed the tree: a reused mark or a skipped run says nothing about the reviewers.
fn ran(record: &Value) -> bool {
    !matches!(text(record, "status"), Some("mark-reused" | "skipped"))
}

/// The newest own panel of this repo and branch, on another run and tree, inside the age limit; the last of equals wins.
pub(super) fn previous_panel<'a>(
    records: &'a [Value],
    current: &Current<'_>,
    now: u64,
) -> Option<&'a Value> {
    let mut best: Option<(u64, &Value)> = None;

    for record in records {
        let Some(at) = record.get("at").and_then(Value::as_u64) else {
            continue;
        };
        let other = |key: &str, own: &str| text(record, key).is_some_and(|found| found != own);
        let fits = text(record, "kind") == Some("review")
            && ran(record)
            && record.get("own").and_then(Value::as_bool) == Some(true)
            && other("run", current.run)
            && other("tree", current.tree)
            && text(record, "repo") == current.repo
            && text(record, "branch") == current.branch
            && now.saturating_sub(at) <= INFER_MAX_AGE_MS;

        if fits && best.is_none_or(|(newest, _)| at >= newest) {
            best = Some((at, record));
        }
    }

    best.map(|(_, record)| record)
}

fn reported(panel: &Value) -> impl Iterator<Item = (&str, &Value)> {
    panel
        .get("reviewers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|tally| {
            let name = text(tally, "name").unwrap_or_default();

            tally
                .get("findings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(move |one| (name, one))
        })
}

fn findings(panel: &Value) -> impl Iterator<Item = &Value> {
    reported(panel).map(|(_, one)| one)
}

/// The reviewer, severity, file and line of a finding.
fn spot<'a>(
    (name, one): (&'a str, &'a Value),
) -> (&'a str, Option<&'a str>, Option<&'a str>, Option<i64>) {
    let line = one.get("line").and_then(Value::as_i64);

    (name, text(one, "severity"), text(one, "file"), line)
}

/// The ids of `earlier`'s findings whose spot `current` still reports as open. The spot, not the id, so that a
/// finding the reviewer words differently this time is not taken as fixed.
pub(super) fn still_open<'a>(earlier: &'a Value, current: &Value) -> BTreeSet<&'a str> {
    let open: BTreeSet<_> = reported(current)
        .filter(|(_, one)| text(one, "outcome") == Some("open"))
        .map(spot)
        .collect();

    reported(earlier)
        .filter(|found| open.contains(&spot(*found)))
        .filter_map(|(_, one)| text(one, "id"))
        .collect()
}

/// The panel's open change requests with no outcome recorded for its run.
pub(super) fn pending_findings(panel: &Value, records: &[Value]) -> Vec<Pending> {
    let run = text(panel, "run");
    let decided: BTreeSet<&str> = records
        .iter()
        .filter(|record| {
            text(record, "kind") == Some("review-outcome") && text(record, "run") == run
        })
        .filter_map(|record| record.get("outcomes").and_then(Value::as_array))
        .flatten()
        .filter_map(|one| text(one, "id"))
        .collect();

    findings(panel)
        .filter(|one| {
            text(one, "outcome") == Some("open")
                && text(one, "severity") == Some(Severity::ChangeRequested.name())
        })
        .filter_map(|one| {
            let id = text(one, "id").filter(|id| !decided.contains(id))?;

            Some(Pending {
                id: id.to_owned(),
                file: text(one, "file").unwrap_or_default().to_owned(),
                line: one.get("line").and_then(Value::as_i64),
            })
        })
        .collect()
}

/// The code unit at `at` when it is an octal digit.
fn octal(units: &[u16], at: usize) -> Option<u16> {
    units
        .get(at)
        .and_then(|unit| unit.checked_sub(u16::from(b'0')))
        .filter(|digit| *digit < 8)
}

/// The byte a simple escape names; any other character after a backslash stands for the backslash itself.
fn simple(unit: u16) -> u8 {
    match u8::try_from(unit).ok() {
        Some(b'n') => 10,
        Some(b't') => 9,
        Some(b'r') => 13,
        Some(b'a') => 7,
        Some(b'b') => 8,
        Some(b'f') => 12,
        Some(b'v') => 11,
        Some(b'"') => 34,
        _ => 92,
    }
}

/// Unquote git's C-style path as JavaScript does: by UTF-16 unit, a lone surrogate unit giving U+FFFD, an octal escape past 255 wrapping to a byte.
fn unquote(quoted: &str) -> String {
    let inner = quoted.strip_prefix('"').unwrap_or(quoted);
    let body = inner.strip_suffix('"').unwrap_or(inner);
    let units: Vec<u16> = body.encode_utf16().collect();
    let mut bytes: Vec<u8> = Vec::new();
    let mut at = 0_usize;

    while let Some(unit) = units.get(at).copied() {
        if unit != u16::from(b'\\') {
            match char::from_u32(u32::from(unit)) {
                Some(found) => bytes.extend_from_slice(found.encode_utf8(&mut [0; 4]).as_bytes()),
                None => bytes.extend_from_slice("\u{FFFD}".as_bytes()),
            }
            at = at.saturating_add(1);
        } else if let (Some(high), Some(mid), Some(low)) = (
            octal(&units, at.saturating_add(1)),
            octal(&units, at.saturating_add(2)),
            octal(&units, at.saturating_add(3)),
        ) {
            let value = u32::from(high)
                .saturating_mul(64)
                .saturating_add(u32::from(mid).saturating_mul(8))
                .saturating_add(u32::from(low));

            bytes.push(u8::try_from(value & 0xFF).unwrap_or_default());
            at = at.saturating_add(4);
        } else {
            bytes.push(units.get(at.saturating_add(1)).copied().map_or(92, simple));
            at = at.saturating_add(2);
        }
    }

    String::from_utf8_lossy(&bytes).into_owned()
}

/// The old path a `--- ` line names; None for `/dev/null`.
fn old_path(line: &str) -> Option<String> {
    let raw = line.strip_prefix("--- ").unwrap_or(line);
    let raw = raw.strip_suffix('\r').unwrap_or(raw);
    // git ends the name of a path with a space in it with a tab; that tab, and nothing else, is not part of the name
    let path = if raw.starts_with('"') {
        unquote(raw)
    } else {
        raw.strip_suffix('\t').unwrap_or(raw).to_owned()
    };

    if path == "/dev/null" {
        return None;
    }

    Some(
        path.strip_prefix("a/")
            .map_or_else(|| path.clone(), str::to_owned),
    )
}

/// The old-side lines each hunk of a `-U0` diff covers, per file; a pure insertion counts as the one line it follows.
pub(super) fn changed_ranges(diff: &str) -> Ranges {
    let mut ranges: Ranges = Vec::new();
    let mut file: Option<String> = None;
    let mut header = false;

    for line in diff.split('\n') {
        if line.starts_with("diff --git ") {
            file = None;
            header = true;
        } else if header && line.starts_with("--- ") {
            file = old_path(line);
        } else if let (Some(found), Some(name)) = (HUNK.find(line), file.as_ref()) {
            let number = |index: usize| {
                js::group(&found, line, index).and_then(|digits| digits.parse::<i64>().ok())
            };
            let (Some(start), count) = (
                number(1),
                js::group(&found, line, 2).map_or(Some(1), |_| number(2)),
            ) else {
                continue;
            };
            let span = Span {
                start,
                end: start
                    .saturating_add(count.unwrap_or(1).max(1))
                    .saturating_sub(1),
            };

            header = false;

            match ranges.iter_mut().find(|(known, _)| known == name) {
                Some((_, spans)) => spans.push(span),
                None => ranges.push((name.clone(), vec![span])),
            }
        }
    }

    ranges
}

fn touches(spans: &[Span], line: Option<i64>) -> bool {
    let window = i64::from(LINE_WINDOW);

    line.is_some_and(|found| {
        spans.iter().any(|span| {
            span.start.saturating_sub(window) <= found && found <= span.end.saturating_add(window)
        })
    })
}

/// The ids whose lines changed within the window (fixed) and the rest (skipped), each in the order of `pending`.
pub(super) fn infer_outcomes(pending: &[Pending], ranges: &Ranges) -> (Vec<String>, Vec<String>) {
    let (fixed, skipped): (Vec<&Pending>, Vec<&Pending>) = pending.iter().partition(|one| {
        ranges
            .iter()
            .find(|(name, _)| *name == one.file)
            .is_some_and(|(_, spans)| touches(spans, one.line))
    });
    let ids = |list: Vec<&Pending>| list.into_iter().map(|one| one.id.clone()).collect();

    (ids(fixed), ids(skipped))
}
