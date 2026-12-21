//! `findings ingest`: the bot-opened review threads of a PR, recorded as findings (`threadFindings` and `ingest` of the TypeScript command).
//!
//! The command reads the PR's context from `pr context --full --json`, which the caller runs ([`request`] builds its words); [`record`]
//! turns that JSON into findings and stores each one once.

use serde::Serialize;
use serde_json::Value;

use crate::args::Read;
use crate::failure::Failure;
use crate::ids::bot_id;
use crate::js;
use crate::store::Store;
use crate::summary::summary_of;

const USAGE: &str = "usage: overbridge findings ingest [<repo>] [--pr <n>] [--fresh]";

const BODY_HEAD_UNITS: usize = 300;

/// The words of `pr context` that read the PR this command was asked about, or why the command cannot start.
pub(crate) fn request(words: &crate::args::Words) -> Result<Vec<String>, Failure> {
    if words.positionals.len() > 1 {
        return Err(Failure::from(USAGE));
    }
    let mut argv: Vec<String> = vec!["pr".to_owned(), "context".to_owned()];

    argv.extend(words.positionals.iter().cloned());

    if let Some(pr) = &words.pr {
        argv.extend(["--pr".to_owned(), pr.clone()]);
    }

    if words.read == Read::Fresh {
        argv.push("--fresh".to_owned());
    }
    argv.extend(["--full".to_owned(), "--json".to_owned()]);

    Ok(argv)
}

/// `/\b<word>\b/` over text already lowercased.
fn has_word(text: &str, word: &str) -> bool {
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';

    text.match_indices(word).any(|(at, _)| {
        let before = text.get(..at).and_then(|head| head.chars().next_back());
        let after = text
            .get(at.saturating_add(word.len())..)
            .and_then(|tail| tail.chars().next());

        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

/// The first 300 units of a comment without its HTML comments, lowercased (JavaScript's `i` flag folds only ASCII here).
fn head_of(body: &str) -> String {
    js::utf16_prefix(&js::strip_comments(body, ""), BODY_HEAD_UNITS).to_ascii_lowercase()
}

fn source_of(login: &str) -> &'static str {
    let lowered = login.to_lowercase();

    if lowered.contains("coderabbit") {
        "coderabbit"
    } else if lowered.contains("copilot") {
        "copilot"
    } else {
        "other-bot"
    }
}

/// The severity a `CodeRabbit` badge states; any other bot states none.
fn severity_of(source: &str, body: &str) -> &'static str {
    if source != "coderabbit" {
        return "unrated";
    }
    let head = head_of(body);

    if ["critical", "\u{1f534}", "\u{1f7e0}", "potential issue"]
        .iter()
        .any(|word| head.contains(word))
        || has_word(&head, "major")
    {
        "change-requested"
    } else if has_word(&head, "minor")
        || has_word(&head, "trivial")
        || ["\u{1f7e1}", "nitpick", "\u{1f9f9}", "\u{1f535}"]
            .iter()
            .any(|word| head.contains(word))
    {
        "nit"
    } else {
        "unrated"
    }
}

/// The tag in a `CodeRabbit` badge, else empty.
fn category_of(body: &str) -> String {
    let head = head_of(body);

    [
        "potential issue",
        "refactor suggestion",
        "nitpick",
        "verification",
    ]
    .iter()
    .filter_map(|tag| head.find(tag).map(|at| (at, *tag)))
    .min_by_key(|(at, _)| *at)
    .map_or_else(String::new, |(_, tag)| tag.to_owned())
}

/// A finding as `threadFindings` stored it, keys in its order.
#[derive(Serialize)]
struct Stored {
    kind: &'static str,
    id: String,
    at: u64,
    ws: String,
    source: &'static str,
    reviewer: String,
    thread: String,
    file: String,
    line: u64,
    severity: &'static str,
    category: String,
    summary: String,
    recommendation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pr: Option<u64>,
}

#[derive(Serialize)]
struct Shown<'rec> {
    id: &'rec str,
    thread: &'rec str,
    source: &'static str,
    file: &'rec str,
    line: u64,
    severity: &'static str,
    summary: &'rec str,
}

#[derive(Serialize)]
struct Outcome<'rec> {
    recorded: usize,
    pr: u64,
    findings: Vec<Shown<'rec>>,
}

fn text<'val>(object: &'val Value, key: &str) -> &'val str {
    object.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// One finding per bot-opened thread, from its first comment; a human's thread, or a first comment with no text, is none.
fn stored_from(thread: &Value, ws: &str, repo: &str, pr: u64, now_ms: u64) -> Option<Stored> {
    let first = thread.get("comments")?.as_array()?.first()?;
    let body = text(first, "body");

    if thread.get("bot").and_then(Value::as_bool) != Some(true) || js::trim(body).is_empty() {
        return None;
    }
    let author = text(first, "author");
    let source = source_of(author);
    let file = text(thread, "path");
    let line = thread
        .get("line")
        .and_then(Value::as_u64)
        .filter(|line| *line > 0)
        .unwrap_or_default();

    Some(Stored {
        kind: "finding",
        id: bot_id(source, author, file, &line.to_string(), body),
        at: now_ms,
        ws: ws.to_owned(),
        source,
        reviewer: author.to_owned(),
        thread: text(thread, "id").to_owned(),
        file: file.to_owned(),
        line,
        severity: severity_of(source, body),
        category: category_of(body),
        summary: summary_of(body),
        recommendation: js::trim(body).to_owned(),
        repo: (!repo.is_empty()).then(|| repo.to_owned()),
        pr: Some(pr),
    })
}

/// The `<owner>/<repo>#<n>` of the context as the repo's name and the PR number.
fn target(pr: &str) -> Option<(&str, u64)> {
    let (slug, number) = pr.rsplit_once('#')?;

    Some((
        slug.rsplit('/').next().unwrap_or(slug),
        number.parse().ok()?,
    ))
}

/// Records the bot threads of the context JSON that `pr context --full --json` printed; the reply is the JSON line the command printed.
pub(crate) fn record(
    context: &str,
    ws: &str,
    now_ms: u64,
    store: &Store,
) -> Result<String, Failure> {
    let bundle: Value = serde_json::from_str(context)
        .map_err(|err| Failure(format!("no PR context: not JSON ({err})")))?;
    let Some((repo, pr)) = target(text(&bundle, "pr")) else {
        return Err(Failure("no PR context: the answer names no PR".to_owned()));
    };
    let threads = bundle
        .get("threads")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let found: Vec<Stored> = threads
        .iter()
        .filter_map(|thread| stored_from(thread, ws, repo, pr, now_ms))
        .collect();
    let have = store.finding_ids(ws);
    let fresh: Vec<&Stored> = found
        .iter()
        .filter(|each| !have.contains(&each.id))
        .collect();

    store.append(ws, &fresh)?;

    serde_json::to_string(&Outcome {
        recorded: found.len(),
        pr,
        findings: found
            .iter()
            .map(|each| Shown {
                id: &each.id,
                thread: &each.thread,
                source: each.source,
                file: &each.file,
                line: each.line,
                severity: each.severity,
                summary: &each.summary,
            })
            .collect(),
    })
    .map_err(|err| Failure(err.to_string()))
}
