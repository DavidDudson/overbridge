//! What `review aggregate` leaves behind: the panel's history record, findings store and progress review
//! fact, with `review outcome`'s folders, file modes and cut-off.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_shellview::js::{self, replace_with, trim, utf16_len, utf16_prefix};
use ob_shellview::redact_command;
use regress::Regex;
use serde_json::{Map, Value, json};

/// A history file is cut to its newest half past this many bytes.
const HISTORY_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// A summary is kept to this many characters.
const SUMMARY_MAX_CHARS: usize = 160;

/// Code spans longer than this are dropped from a summary; short ones are identifiers and stay.
const CODE_SPAN_MAX: usize = 40;

/// The summary a stored finding keeps, cut to this many characters.
const STORED_SUMMARY_MAX_CHARS: usize = 300;

/// A reason a plan skipped a persona is kept to this many characters.
pub(super) const REASON_MAX_CHARS: usize = 120;

static CODE_BLOCK: LazyLock<Regex> = LazyLock::new(|| js::re(r"```[\s\S]*?(?:```|$)", "g"));
static CODE_SPAN: LazyLock<Regex> = LazyLock::new(|| js::re(r"`([^`\n]*)`", "g"));
static WHITESPACE: LazyLock<Regex> = LazyLock::new(|| js::re(r"\s+", "g"));

/// `safeName`: anything but a word character, `@`, `.` or `-` becomes `_`.
pub(super) fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|found| {
            if found.is_ascii_alphanumeric() || matches!(found, '_' | '@' | '.' | '-') {
                found
            } else {
                '_'
            }
        })
        .collect()
}

/// `<dir>/<ws>.jsonl`.
pub(super) fn file_of(dir: &Path, ws: &str) -> PathBuf {
    dir.join(format!("{}.jsonl", safe_name(ws)))
}

/// Append `lines` to the `ws` file in `dir` (made 0700 when missing). False when it cannot be written.
pub(super) fn append(dir: &Path, ws: &str, lines: &[Value]) -> bool {
    if lines.is_empty() {
        return true;
    }
    let made = dir.is_dir()
        || DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .is_ok();

    made && ob_fs::append(&file_of(dir, ws), lines).is_ok()
}

/// Cut a history file past `HISTORY_MAX_BYTES` to its newest half.
pub(super) fn cut_history(file: &Path) {
    if std::fs::metadata(file).is_ok_and(|found| found.len() > HISTORY_MAX_BYTES)
        && let Ok(text) = std::fs::read_to_string(file)
    {
        let lines: Vec<&str> = text.split('\n').filter(|row| !row.is_empty()).collect();
        let kept = lines.get(lines.len() / 2..).unwrap_or_default().join("\n");

        drop(ob_fs::write_atomic_mode(
            file,
            format!("{kept}\n").as_bytes(),
            0o600,
        ));
    }
}

/// Append one record to the history of `ws`, then cut the file when it has grown.
pub(super) fn append_history(meta: &Path, ws: &str, record: &Value) -> bool {
    let dir = meta.join("history");

    if !append(&dir, ws, std::slice::from_ref(record)) {
        return false;
    }
    cut_history(&file_of(&dir, ws));

    true
}

/// The ids of the findings the store already holds for `ws`.
fn stored_ids(dir: &Path, ws: &str) -> Vec<String> {
    let Ok(bytes) = std::fs::read(file_of(dir, ws)) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);

    text.split('\n')
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|record| record.get("kind").and_then(Value::as_str) == Some("finding"))
        .filter_map(|record| record.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

/// Append records to the findings store of `ws`. A finding already stored is not stored again, so a panel aggregated twice does not grow the file.
pub(super) fn append_findings(meta: &Path, ws: &str, records: Vec<Value>) -> bool {
    let dir = meta.join("findings");
    let have = stored_ids(&dir, ws);
    let fresh: Vec<Value> = records
        .into_iter()
        .filter(|record| {
            record.get("kind").and_then(Value::as_str) != Some("finding")
                || !record
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| have.iter().any(|stored| stored == id))
        })
        .collect();

    append(&dir, ws, &fresh)
}

/// Give each fix `review outcome` recorded among `ids` the commit `head`, once `head` has moved past `reviewed`, the commit their panel run read.
pub(super) fn stamp_fixes(
    meta: &Path,
    ws: &str,
    ids: &BTreeSet<&str>,
    (reviewed, head): (&str, &str),
    now: u64,
) -> bool {
    let dir = meta.join("findings");

    if reviewed == head {
        return true;
    }
    let Ok(bytes) = std::fs::read(file_of(&dir, ws)) else {
        return true;
    };
    let records: Vec<Value> = String::from_utf8_lossy(&bytes)
        .split('\n')
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    // the last decision stands
    let decided: BTreeMap<&str, &Value> = records
        .iter()
        .filter(|record| record.get("kind").and_then(Value::as_str) == Some("disposition"))
        .filter_map(|record| Some((record.get("id")?.as_str()?, record)))
        .collect();
    let stamped: Vec<Value> = decided
        .into_iter()
        .filter(|(id, decision)| {
            let said = |key: &str| decision.get(key).and_then(Value::as_str);

            ids.contains(id)
                && said("outcome") == Some("actioned")
                && said("by") == Some("review-outcome")
                && said("fixSha").is_none()
        })
        .filter_map(|(_, decision)| {
            let mut next = decision.as_object()?.clone();

            next.insert("at".to_owned(), json!(now));
            next.insert("fixSha".to_owned(), json!(head));

            Some(Value::Object(next))
        })
        .collect();

    append(&dir, ws, &stamped)
}

/// [`stamp_fixes`] over the findings of the newest panel run on `repo`'s `branch`.
pub(super) fn stamp_last_panel(
    meta: &Path,
    ws: &str,
    (repo, branch): (&str, &str),
    head: &str,
    now: u64,
) -> bool {
    let Ok(bytes) = std::fs::read(file_of(&meta.join("history"), ws)) else {
        return true;
    };
    let panel = String::from_utf8_lossy(&bytes)
        .split('\n')
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|record| {
            let said = |key: &str| record.get(key).and_then(Value::as_str);

            said("kind") == Some("review")
                && said("repo") == Some(repo)
                && said("branch") == Some(branch)
        });
    let Some(panel) = panel else {
        return true;
    };
    let Some(reviewed) = panel.get("head").and_then(Value::as_str) else {
        return true;
    };
    let ids: BTreeSet<&str> = panel
        .get("reviewers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tally| tally.get("findings")?.as_array())
        .flatten()
        .filter_map(|one| one.get("id")?.as_str())
        .collect();

    stamp_fixes(meta, ws, &ids, (reviewed, head), now)
}

/// FNV-1a, 32 bits, as 8 hex digits, over the UTF-16 code units of the text.
fn fnv(text: &str) -> String {
    let hash = text.encode_utf16().fold(0x811c_9dc5_u32, |hash, unit| {
        (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193)
    });

    format!("{hash:08x}")
}

/// A finding's id: stable across a rerun of the same reviewer saying the same thing about the same line. The
/// summary counts by its words, so another issue there never inherits this one's decision.
pub(super) fn finding_id(
    persona: &str,
    severity: &str,
    file: &str,
    line: i64,
    summary: &str,
) -> String {
    let said = summary
        .split(|one: char| !one.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ");

    fnv(&format!("{persona}\0{severity}\0{file}\0{line}\0{said}"))
}

/// The summary line as history keeps it: single line, code blocks and long code spans removed, secrets blanked, cut.
pub(super) fn redact_summary(text: &str) -> String {
    let no_blocks = replace_with(&CODE_BLOCK, text, true, |_| "…".to_owned());
    let no_code = replace_with(&CODE_SPAN, &no_blocks, true, |found| {
        let span = js::sub(&no_blocks, found.start(), found.end());
        let inner = js::group(found, &no_blocks, 1).unwrap_or_default();

        if utf16_len(inner) > CODE_SPAN_MAX {
            "…".to_owned()
        } else {
            span.to_owned()
        }
    });
    let clean = redact_command(&no_code);

    if utf16_len(&clean) > SUMMARY_MAX_CHARS {
        format!("{}…", utf16_prefix(&clean, SUMMARY_MAX_CHARS - 1))
    } else {
        clean
    }
}

/// One finding as a reviewer reported it.
pub(super) struct Found<'a> {
    pub(super) persona: &'a str,
    pub(super) severity: &'a str,
    pub(super) category: &'a str,
    pub(super) file: &'a str,
    pub(super) line: i64,
    pub(super) summary: &'a str,
}

/// The history record of one finding with its outcome.
pub(super) fn finding_record(found: &Found<'_>, outcome: &str) -> Value {
    json!({
        "id": finding_id(
            found.persona,
            found.severity,
            found.file,
            found.line,
            found.summary,
        ),
        "severity": found.severity,
        "category": utf16_prefix(found.category, 60),
        "file": found.file,
        "line": found.line,
        "summary": redact_summary(found.summary),
        "outcome": outcome,
    })
}

/// `runId`: when the plan started in base 36, then the first seven characters of its head, else its branch, else `x`.
pub(super) fn run_id(started_at: u64, branch: Option<&str>, head: Option<&str>) -> Option<String> {
    let mut digits = Vec::new();
    let mut left = started_at;

    while left > 0 {
        digits.push(char::from_digit(u32::try_from(left % 36).ok()?, 36)?);
        left /= 36;
    }
    let base36: String = if digits.is_empty() {
        "0".to_owned()
    } else {
        digits.iter().rev().collect()
    };
    let from = head.or(branch).unwrap_or("x");

    let units: Vec<u16> = from.encode_utf16().take(7).collect();

    Some(format!("{base36}-{}", String::from_utf16(&units).ok()?))
}

fn status_of(tally: &Value) -> &str {
    tally.get("status").and_then(Value::as_str).unwrap_or("ok")
}

/// A panel is `ok` while at least one reviewer returned a result; every reviewer failing is that status; none at all is `skipped`.
pub(super) fn panel_status(reviewers: &[Value]) -> String {
    let ran: Vec<&Value> = reviewers
        .iter()
        .filter(|tally| status_of(tally) != "skipped")
        .collect();
    let Some(first) = ran.first() else {
        return if reviewers.is_empty() {
            "skipped"
        } else {
            "ok"
        }
        .to_owned();
    };

    if ran.iter().any(|tally| status_of(tally) == "ok") {
        "ok".to_owned()
    } else {
        tally_status(first)
    }
}

fn tally_status(tally: &Value) -> String {
    tally
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("failed")
        .to_owned()
}

/// What a mob-review panel left to fix: change-requested findings and nits after the filters, not future ones.
pub(super) fn findings_to_fix(record: &Value) -> u64 {
    let kept = |tally: &Value, key: &str| {
        tally
            .get("kept")
            .and_then(|counts| counts.get(key))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };

    record
        .get("reviewers")
        .and_then(Value::as_array)
        .map_or(0, |tallies| {
            tallies.iter().fold(0_u64, |sum, tally| {
                sum.saturating_add(kept(tally, "changeRequested"))
                    .saturating_add(kept(tally, "nit"))
            })
        })
}

/// Who a panel ran for and what became of it.
pub(super) struct RecordMeta<'meta> {
    pub(super) own: bool,
    pub(super) at: u64,
    pub(super) repo: Option<&'meta str>,
    pub(super) status: Option<&'meta str>,
}

fn non_empty(value: Option<&Value>) -> Option<Value> {
    value
        .filter(|found| found.as_str().is_none_or(|text| !text.is_empty()))
        .cloned()
}

/// The history record for one aggregated panel; `plan` is the saved `plan.json`.
pub(super) fn review_record(plan: Option<&Value>, tally: &[Value], meta: &RecordMeta<'_>) -> Value {
    let scope = |key: &str| {
        plan.and_then(|found| found.get("scope"))
            .and_then(|found| found.get(key))
    };
    let skipped = plan
        .and_then(|found| found.get("skipped"))
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let names: Vec<Value> = skipped
        .iter()
        .filter_map(|one| one.get("name").cloned())
        .collect();
    let mut record = Map::new();

    record.insert("kind".to_owned(), json!("review"));
    record.insert("at".to_owned(), json!(meta.at));
    record.insert("own".to_owned(), json!(meta.own));
    record.insert("reviewers".to_owned(), json!(tally));
    record.insert("skipped".to_owned(), Value::Array(names));

    let started = plan
        .and_then(|found| found.get("startedAt"))
        .and_then(Value::as_u64);
    let fields: [(&str, Option<Value>); 11] = [
        ("repo", meta.repo.map(|name| json!(name))),
        ("branch", scope("branch").cloned()),
        ("head", scope("head").cloned()),
        ("tree", scope("tree").cloned()),
        (
            "pr",
            plan.and_then(|found| found.get("pr"))
                .and_then(|pr| pr.get("number"))
                .cloned(),
        ),
        (
            "lines",
            plan.and_then(|found| found.get("size"))
                .and_then(|size| size.get("lines"))
                .cloned(),
        ),
        ("base", scope("base").cloned()),
        (
            "trigger",
            non_empty(plan.and_then(|found| found.get("trigger"))),
        ),
        ("startedAt", started.map(|at| json!(at))),
        (
            "wallMs",
            started.map(|at| json!(meta.at.saturating_sub(at))),
        ),
        (
            "run",
            started
                .and_then(|at| {
                    run_id(
                        at,
                        scope("branch").and_then(Value::as_str),
                        scope("head").and_then(Value::as_str),
                    )
                })
                .map(|id| json!(id)),
        ),
    ];

    for (key, value) in fields {
        if let Some(found) = value {
            record.insert(key.to_owned(), found);
        }
    }

    if !skipped.is_empty() {
        let why: Vec<Value> = skipped
            .iter()
            .map(|one| {
                let reason = one
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default();

                json!({ "name": one.get("name"), "reason": utf16_prefix(reason, REASON_MAX_CHARS) })
            })
            .collect();

        record.insert("skippedWhy".to_owned(), Value::Array(why));
    }

    if let Some(found) = plan.and_then(|found| found.get("codeReview")) {
        record.insert("codeReview".to_owned(), found.clone());
    }

    if let Some(panel) = non_empty(plan.and_then(|found| found.get("panel"))) {
        record.insert("panel".to_owned(), panel);
    }
    let status = meta
        .status
        .map_or_else(|| panel_status(tally), str::to_owned);

    record.insert("status".to_owned(), json!(status));

    Value::Object(record)
}

/// The text of a finding as the persona wrote it, which only the persona's output file keeps.
pub(super) struct Full<'text> {
    pub(super) summary: &'text str,
    pub(super) detail: &'text str,
    pub(super) suggestion: &'text str,
    pub(super) bug: Option<bool>,
    pub(super) proof: &'text str,
}

/// A finding's text by reviewer, severity, file, line and id.
pub(super) type FullBy<'find, 'text> =
    dyn Fn(&str, &str, &str, i64, &str) -> Option<Full<'text>> + 'find;

/// Where a panel ran, for the stored findings.
pub(super) struct PanelMeta<'meta> {
    pub(super) ws: &'meta str,
    pub(super) repo: Option<&'meta str>,
    pub(super) pr: Option<u64>,
    pub(super) branch: Option<&'meta str>,
    pub(super) run: Option<&'meta str>,
    /// The commit the panel reviewed.
    pub(super) sha: Option<&'meta str>,
}

fn auto_of(outcome: &str) -> Option<(&'static str, &'static str)> {
    match outcome {
        "duplicate" => Some((
            "duplicate",
            "dropped by the aggregate: a persona already raised it nearby",
        )),
        "copilot-duplicate" => Some((
            "duplicate",
            "dropped by the aggregate: Copilot already commented on these lines",
        )),
        "style-dropped" => Some((
            "nitpick-style",
            "dropped by the aggregate: a style nit on someone else's code",
        )),
        _ => None,
    }
}

/// `reviewer` is `coderabbit-cli` for the `CodeRabbit` CLI, a panel persona otherwise.
fn source_of(reviewer: &str) -> &'static str {
    if reviewer == "coderabbit-cli" {
        "coderabbit-cli"
    } else {
        "panel"
    }
}

fn recommendation(full: &Full<'_>) -> String {
    let suggestion = if full.suggestion.is_empty() {
        String::new()
    } else {
        format!("Suggestion: {}", full.suggestion)
    };
    let joined = [full.detail, suggestion.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");

    if joined.is_empty() {
        full.summary.to_owned()
    } else {
        joined
    }
}

/// The repo, PR, branch and run a panel ran in, on a stored finding; each only when there is one.
fn add_meta(stored: &mut Value, meta: &PanelMeta<'_>) {
    let fields = [
        (
            "repo",
            meta.repo
                .filter(|repo| !repo.is_empty())
                .map(|repo| json!(repo)),
        ),
        ("pr", meta.pr.map(|number| json!(number))),
        (
            "branch",
            meta.branch
                .filter(|branch| !branch.is_empty())
                .map(|branch| json!(branch)),
        ),
        (
            "run",
            meta.run.filter(|run| !run.is_empty()).map(|run| json!(run)),
        ),
        (
            "sha",
            meta.sha.filter(|sha| !sha.is_empty()).map(|sha| json!(sha)),
        ),
    ];

    if let Some(object) = stored.as_object_mut() {
        for (key, value) in fields {
            if let Some(found) = value {
                object.insert(key.to_owned(), found);
            }
        }
    }
}

/// What the reviewer said of a possible bug, on a stored finding; each only when said.
fn add_proof(stored: &mut Value, full: &Full<'_>) {
    let fields = [
        ("bug", full.bug.map(|bug| json!(bug))),
        (
            "proof",
            Some(full.proof)
                .filter(|proof| !proof.is_empty())
                .map(|proof| json!(proof)),
        ),
    ];

    if let Some(object) = stored.as_object_mut() {
        object.extend(
            fields
                .into_iter()
                .filter_map(|(key, value)| Some((key.to_owned(), value?))),
        );
    }
}

/// Findings-store records for one panel: every reviewer finding, and a disposition for each the aggregate
/// dropped.
///
/// `full` finds text by reviewer, severity, file, line and id; a finding it cannot find is skipped.
pub(super) fn panel_records(
    tally: &[Value],
    full: &FullBy<'_, '_>,
    meta: &PanelMeta<'_>,
    now: u64,
) -> Vec<Value> {
    let mut out = Vec::new();

    for reviewer in tally {
        let name = reviewer
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let found = reviewer
            .get("findings")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);

        for one in found {
            let text = |key: &str| one.get(key).and_then(Value::as_str).unwrap_or_default();
            let line = one.get("line").and_then(Value::as_i64).unwrap_or(0);
            let Some(whole) = full(name, text("severity"), text("file"), line, text("id")) else {
                continue;
            };
            let severity = ["change-requested", "nit", "future"]
                .into_iter()
                .find(|known| *known == text("severity"))
                .unwrap_or("unrated");
            let squashed = replace_with(&WHITESPACE, whole.summary, true, |_| " ".to_owned());
            let mut stored = json!({
                "kind": "finding",
                "id": text("id"),
                "at": now,
                "ws": meta.ws,
                "source": source_of(name),
                "reviewer": name,
                "file": text("file"),
                "line": line,
                "severity": severity,
                "category": text("category"),
                "summary": utf16_prefix(trim(&squashed), STORED_SUMMARY_MAX_CHARS),
                "recommendation": recommendation(&whole),
            });

            add_proof(&mut stored, &whole);
            add_meta(&mut stored, meta);
            out.push(stored);

            if let Some((reason, note)) = auto_of(text("outcome")) {
                out.push(json!({
                    "kind": "disposition",
                    "at": now,
                    "ws": meta.ws,
                    "id": text("id"),
                    "outcome": "not-actioned",
                    "reason": reason,
                    "note": note,
                    "by": "aggregate",
                }));
            }
        }
    }

    out
}
