//! The `CodeRabbit` CLI as a mob-review reviewer: its `review --agent` stream (`NDJSON`, one event a line) as the panel's reviewer
//! file, and why a run produced no findings. Pure. A reviewer that could not run is never a clean pass: the result carries a `status` and a `reason`.

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value, json};

use super::panel::CODERABBIT;

/// The program the CLI installs.
pub(super) const BIN: &str = "coderabbit";

pub(super) const INSTALL_HINT: &str = "install it with `curl -fsSL https://cli.coderabbit.ai/install.sh | sh` or `brew install coderabbit`, then run `coderabbit auth login`";

/// Characters JavaScript reads as white space.
const fn js_space(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn trim(text: &str) -> &str {
    text.trim_matches(js_space)
}

/// What the review covers: the branch's commits since the base commit, or the working tree when nothing is committed yet.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Branch,
    WorkingTree,
}

/// The arguments of `coderabbit review`.
pub(super) fn review_args(mode: Mode, base_commit: &str, flags: &[String]) -> Vec<String> {
    let place: Vec<&str> = match mode {
        Mode::Branch => vec!["--committed", "--base-commit", base_commit],
        Mode::WorkingTree => vec![
            "--uncommitted",
            "--include-untracked",
            "--base-commit",
            base_commit,
        ],
    };

    ["review", "--agent"]
        .into_iter()
        .chain(place)
        .map(str::to_owned)
        .chain(flags.iter().cloned())
        .collect()
}

struct Event {
    kind: String,
    raw: Map<String, Value>,
}

/// The events in `output`, one JSON object with a string `type` a line, and how many lines were not.
fn parse_stream(output: &str) -> (Vec<Event>, usize) {
    let mut events = Vec::new();
    let mut stray = 0_usize;

    for line in output.split('\n') {
        if trim(line).is_empty() {
            continue;
        }

        match serde_json::from_str::<Value>(line) {
            Ok(Value::Object(raw)) if raw.get("type").is_some_and(Value::is_string) => {
                let kind = raw
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();

                events.push(Event { kind, raw });
            }
            _ => stray = stray.saturating_add(1),
        }
    }

    (events, stray)
}

/// The panel severity for `CodeRabbit`'s: critical and major block, minor is a nit, trivial and info are for later. An unknown word is a nit.
pub(super) fn severity_of(word: &str) -> &'static str {
    match word.to_lowercase().as_str() {
        "critical" | "major" => "change-requested",
        "trivial" | "info" | "none" => "future",
        _ => "nit",
    }
}

fn text(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .map_or_else(String::new, |found| trim(found).to_owned())
}

/// `suggestions` is a string, or a list of strings and objects: each as text.
fn suggestion_text(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(one)) => Some(trim(one))
            .filter(|kept| !kept.is_empty())
            .map(str::to_owned)
            .into_iter()
            .collect(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(one) => Some(trim(one).to_owned()).filter(|kept| !kept.is_empty()),
                Value::Object(_) => Some(item.to_string()),
                Value::Number(_) | Value::Bool(_) | Value::Null | Value::Array(_) => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn first_line(text: &str) -> &str {
    trim(
        text.split('\n')
            .find(|line| !trim(line).is_empty())
            .unwrap_or_default(),
    )
}

/// A path as the panel keeps it: relative to the repo, no `./`.
fn repo_path(file: &str, root: &str) -> String {
    let trimmed = file.strip_prefix("./").unwrap_or(file);
    let base = root.strip_suffix('/').unwrap_or(root);

    if !root.is_empty()
        && let Some(rest) = trimmed.strip_prefix(&format!("{base}/"))
    {
        return rest.to_owned();
    }

    trimmed.to_owned()
}

fn number(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64)
}

/// One `finding` event as a panel finding. `detail` and `suggestion` keep `CodeRabbit`'s whole text.
fn to_finding(event: &Event, root: &str) -> Value {
    let raw = &event.raw;
    let comment = text(raw.get("comment"));
    let instructions = text(raw.get("codegenInstructions"));
    let title = text(raw.get("title"));
    let start = number(raw.get("startLine")).unwrap_or(0.0);
    let line = raw
        .get("startLine")
        .filter(|value| value.is_number())
        .cloned()
        .unwrap_or_else(|| json!(0));
    let end = match number(raw.get("endLine")) {
        Some(last) if last > start => format!(" (lines {}-{})", shown(start), shown(last)),
        _ => String::new(),
    };
    let detail = if comment.is_empty() {
        instructions.clone()
    } else {
        comment.clone()
    };
    let lead = if comment.is_empty() {
        String::new()
    } else {
        instructions
    };
    let fix: Vec<String> = std::iter::once(lead)
        .chain(suggestion_text(raw.get("suggestions")))
        .filter(|part| !part.is_empty())
        .collect();
    let summary = if !title.is_empty() {
        title
    } else if !first_line(&detail).is_empty() {
        first_line(&detail).to_owned()
    } else {
        "CodeRabbit finding".to_owned()
    };

    json!({
        "severity": severity_of(raw.get("severity").and_then(Value::as_str).unwrap_or_default()),
        "category": "coderabbit",
        "file": repo_path(&text(raw.get("fileName")), root),
        "line": line,
        "summary": summary,
        "detail": trim(&format!("{detail}{end}")),
        "suggestion": fix.join("\n\n"),
    })
}

/// A JSON number as JavaScript prints it.
fn shown(number: f64) -> String {
    if number.fract() == 0.0 {
        format!("{number:.0}")
    } else {
        number.to_string()
    }
}

/// Whether the case-insensitive `source` matches `text`; a pattern that does not compile matches nothing.
fn matches_ci(source: &str, text: &str) -> bool {
    pattern(source).is_some_and(|re| re.is_match(text))
}

fn pattern(source: &str) -> Option<Regex> {
    RegexBuilder::new(source)
        .case_insensitive(true)
        .build()
        .ok()
}

/// The wait a rate-limit message names, as written: `in 56 minutes`.
fn wait_of(message: &str) -> Option<String> {
    let re = pattern(
        r"(?:in|after|wait)\s+((?:\d+\s*(?:days?|hours?|hrs?|minutes?|mins?|seconds?|secs?|[dhms])\s*)+)",
    )?;

    re.captures(message)
        .and_then(|hit| hit.get(1))
        .map(|group| trim(group.as_str()).to_owned())
}

/// One line of at most `limit` UTF-16 units: white space folded, an ellipsis for what was cut.
fn snippet(text: &str, limit: usize) -> String {
    let folded: Vec<&str> = text
        .split(js_space)
        .filter(|part| !part.is_empty())
        .collect();
    let one = folded.join(" ");

    if one.encode_utf16().count() <= limit {
        return one;
    }
    let mut kept = String::new();
    let mut units = 0_usize;

    for ch in one.chars() {
        units = units.saturating_add(ch.len_utf16());

        if units > limit.saturating_sub(1) {
            break;
        }
        kept.push(ch);
    }

    format!("{kept}…")
}

/// What a finished `coderabbit review --agent` run was: the process's end and what it printed.
pub(super) struct Run<'a> {
    pub(super) exit: i64,
    pub(super) timed_out: bool,
    pub(super) seconds: f64,
    pub(super) stdout: &'a str,
    pub(super) stderr: &'a str,
    pub(super) root: &'a str,
    pub(super) timeout_seconds: u32,
}

fn skip_reason(message: &str, complete: Option<&Event>, error: Option<&Event>) -> Option<String> {
    let phase_auth =
        error.is_some_and(|found| found.raw.get("phase").and_then(Value::as_str) == Some("auth"));

    if phase_auth
        || (complete.is_none()
            && matches_ci(
                r"not (logged in|authenticated)|unauthori[sz]ed|auth login",
                message,
            ))
    {
        let hint = if message.is_empty() {
            "run `coderabbit auth login`"
        } else {
            message
        };

        return Some(format!("not authenticated: {hint}"));
    }

    if complete.is_none()
        && matches_ci(
            r"rate.?limit|too many (reviews|requests)|usage limit",
            message,
        )
    {
        let wait = wait_of(message).map_or_else(String::new, |found| format!(", back in {found}"));

        return Some(format!("rate limited{wait}: {}", snippet(message, 200)));
    }

    if let Some(done) = complete
        && text(done.raw.get("status")) == "review_skipped"
    {
        let said = text(done.raw.get("message"));

        return Some(format!(
            "CodeRabbit skipped the review: {}",
            if said.is_empty() {
                "nothing to review"
            } else {
                &said
            }
        ));
    }

    None
}

/// The reason for a failed run that said nothing itself; `unreadable` is the output when nothing in it parsed.
fn why_unfinished(complete: Option<&Event>, unreadable: Option<&str>) -> String {
    if complete.is_some() {
        return "the review did not finish".to_owned();
    }

    unreadable.map_or_else(
        || "the stream ended with no complete event".to_owned(),
        |output| format!("unreadable output: {}", snippet(output, 200)),
    )
}

/// The reviewer file's JSON, keys in the order TypeScript writes them.
fn result(
    ms: Option<i64>,
    in_scope: bool,
    status: &str,
    reason: Option<String>,
    findings: Vec<Value>,
) -> Value {
    let mut out = Map::new();

    out.insert("persona".to_owned(), json!(CODERABBIT));

    if let Some(took) = ms {
        out.insert("ms".to_owned(), json!(took));
    }
    out.insert("inScope".to_owned(), json!(in_scope));
    out.insert("status".to_owned(), json!(status));

    if let Some(why) = reason {
        out.insert("reason".to_owned(), json!(why));
    }
    out.insert("findings".to_owned(), Value::Array(findings));

    Value::Object(out)
}

/// What a finished run amounts to. A timeout is `timed-out`; an auth, install or rate-limit problem is `skipped` with the reason; any other
/// failure, or a stream that never completed, is `failed`. Findings seen before a failure are kept, and the status still says it was partial.
pub(super) fn outcome_of(run: &Run<'_>) -> Value {
    let (events, stray) = parse_stream(run.stdout);
    let findings: Vec<Value> = events
        .iter()
        .filter(|event| event.kind == "finding")
        .map(|event| to_finding(event, run.root))
        .collect();
    let took = format!("{:.0}", (run.seconds * 1000.0).round())
        .parse::<i64>()
        .ok();
    let complete = events.iter().rev().find(|event| event.kind == "complete");
    let error = events.iter().rev().find(|event| event.kind == "error");

    if run.timed_out {
        let kept = if findings.is_empty() {
            String::new()
        } else {
            format!(
                ". The {} findings seen before then are kept",
                findings.len()
            )
        };
        let reason = format!(
            "no result after {} min (review.coderabbit.timeout-seconds){kept}",
            (f64::from(run.timeout_seconds) / 60.0).round()
        );

        return result(took, true, "timed-out", Some(reason), findings);
    }
    let said = [
        error.and_then(|found| found.raw.get("message")),
        error.and_then(|found| found.raw.get("error")),
        complete.and_then(|found| found.raw.get("message")),
    ]
    .into_iter()
    .map(text)
    .find(|candidate| !candidate.is_empty());
    let message = said.unwrap_or_else(|| snippet(run.stderr, 200));

    if let Some(skip) = skip_reason(&message, complete, error) {
        return result(took, false, "skipped", Some(skip), Vec::new());
    }
    let failed = run.exit != 0
        || complete.is_none()
        || complete.is_some_and(|found| text(found.raw.get("outcome")) == "failed")
        || error.is_some();

    if failed {
        let unreadable = (stray > 0 && events.is_empty()).then_some(run.stdout);
        let why = if message.is_empty() {
            why_unfinished(complete, unreadable)
        } else {
            message
        };
        let kept = if findings.is_empty() {
            String::new()
        } else {
            format!(" (incomplete: {} findings kept)", findings.len())
        };

        return result(
            took,
            true,
            "failed",
            Some(format!("exit {}: {}{kept}", run.exit, snippet(&why, 200))),
            findings,
        );
    }
    let unreviewed = complete
        .and_then(|found| number(found.raw.get("unreviewedFileCount")))
        .unwrap_or(0.0);
    let reason =
        (unreviewed > 0.0).then(|| format!("{} files were not reviewed", shown(unreviewed)));

    result(took, true, "ok", reason, findings)
}

/// A result for a reviewer that did not start: not installed, or not signed in. `required` (enabled: true) makes it a failure, else a skip.
pub(super) fn unavailable(reason: &str, required: bool) -> Value {
    result(
        None,
        required,
        if required { "failed" } else { "skipped" },
        Some(reason.to_owned()),
        Vec::new(),
    )
}

/// Why `coderabbit auth status --agent` says a review would be refused; none when it does not say.
pub(super) fn auth_problem(exit: i64, stdout: &str) -> Option<String> {
    let first = snippet(
        stdout
            .split('\n')
            .find(|line| !trim(line).is_empty())
            .unwrap_or_default(),
        120,
    );

    if exit != 0 {
        let after = if first.is_empty() {
            String::new()
        } else {
            format!(": {first}")
        };

        return Some(format!(
            "`coderabbit auth status` exited {exit}{after}. Run `coderabbit auth login`"
        ));
    }

    for line in stdout.split('\n') {
        let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(line) else {
            continue;
        };

        if let Some(credential) = raw.get("reviewCredentialStatus").and_then(Value::as_str)
            && (credential == "reauthentication_required" || credential == "refresh_unavailable")
        {
            return Some(format!(
                "credentials need renewing ({credential}). Run `coderabbit auth login`"
            ));
        }

        if raw.get("authenticated") == Some(&json!(false))
            || raw.get("loggedIn") == Some(&json!(false))
        {
            return Some("not signed in. Run `coderabbit auth login`".to_owned());
        }
    }

    None
}
