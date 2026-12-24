//! What a `UserPromptSubmit` leaves besides the turn snapshot: the watch-turn marker (`src/watch-turn.ts`), the goal a prompt states
//! (the status goal), the cleared approval-nudge memory and the prompt text kept for the Stats tab (`src/human-input.ts`).

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_shellview::js::{self, group};
use regress::Regex;
use serde_json::{Map, Value};

use crate::redact::redact_output;
use crate::util::{cut, plain_dir, private_dir};

/// Every task the watch sends carries this.
const WATCH_MARKER: &str = "overbridge watch:";

const MAX_TEXT_CHARS: usize = 8000;
const MAX_BYTES: u64 = 1_000_000;
const KEEP_BYTES: usize = 500_000;

static SLASH: LazyLock<Regex> = LazyLock::new(|| js::re(r"^\s*/(?:[\w-]+:)?([\w-]+)", ""));
static COMMAND_TAG: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"<command-name>\s*/(?:[\w-]+:)?([\w-]+)", ""));

/// Whether the watch sent `prompt`.
pub(crate) fn is_watch_prompt(prompt: Option<&str>) -> bool {
    prompt.is_some_and(|text| text.contains(WATCH_MARKER))
}

/// The goal a prompt states: a slash command first, else a watch task that is none of them (failed CI).
pub(crate) fn goal_of(prompt: Option<&str>) -> Option<&'static str> {
    let prompt = prompt?;
    let command = SLASH
        .find(prompt)
        .or_else(|| COMMAND_TAG.find(prompt))
        .and_then(|found| group(&found, prompt, 1));
    let by_command = command.and_then(|text| match text {
        "pickup" => Some("resolving feedback"),
        "merge-main" => Some("resolving conflicts"),
        "ship-pr" => Some("shipping"),
        "mob-review" | "review-pr" => Some("reviewing"),
        _ => None,
    });

    by_command.or_else(|| is_watch_prompt(Some(prompt)).then_some("fixing CI"))
}

fn watch_turn(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.watch-turn"))
}

/// Set the marker when the watch sent `prompt`, clear it otherwise.
pub(crate) fn record_watch_turn(
    meta: &Path,
    ws: &str,
    prompt: Option<&str>,
) -> std::io::Result<()> {
    let file = watch_turn(meta, ws);

    if is_watch_prompt(prompt) {
        plain_dir(&meta.join("agent"))?;

        return fs::write(file, "");
    }

    drop(fs::remove_file(file));

    Ok(())
}

/// A new prompt ends the files-nudged-this-turn memory of the approval nudge.
pub(crate) fn clear_seen(meta: &Path, ws: &str) {
    drop(fs::remove_file(
        meta.join("agent").join(format!("{ws}.approvals.seen.json")),
    ));
}

fn file_stem(ws: &str) -> String {
    ws.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '@' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// The newest lines of `text` that fit in `bytes`, from a line boundary.
fn newest_lines(text: &str, bytes: usize) -> String {
    if text.len() <= bytes {
        return text.to_owned();
    }

    let mut size = 0_usize;
    let mut kept: Vec<&str> = Vec::new();

    for line in text.split('\n').filter(|line| !line.is_empty()).rev() {
        size = size.saturating_add(line.len()).saturating_add(1);

        if size > bytes {
            break;
        }

        kept.push(line);
    }

    kept.reverse();

    if kept.is_empty() {
        String::new()
    } else {
        format!("{}\n", kept.join("\n"))
    }
}

/// A prompt as the Stats tab keeps it: the text, the session, when, and whether the person allows keeping it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Typed<'a> {
    pub prompt: Option<&'a str>,
    pub session: Option<&'a str>,
    pub at: u64,
    pub keep: bool,
}

/// Keep what the person typed (not a watch prompt, nothing when `keep` is false), secrets blanked, at most 8000 characters.
pub(crate) fn record_human_input(meta: &Path, ws: &str, typed: &Typed<'_>) -> std::io::Result<()> {
    let Typed {
        prompt,
        session,
        at,
        keep,
    } = *typed;
    let Some(prompt) =
        prompt.filter(|text| !text.is_empty() && keep && !is_watch_prompt(Some(text)))
    else {
        return Ok(());
    };
    let dir = meta.join("human-input");
    let text = cut(
        &redact_output(&cut(prompt, MAX_TEXT_CHARS + 200)),
        MAX_TEXT_CHARS,
    );
    let mut row = Map::new();

    row.insert("at".into(), at.into());
    row.insert("ws".into(), ws.into());
    row.insert("chars".into(), js::utf16_len(prompt).into());
    row.insert("text".into(), text.into());

    if let Some(session) = session.filter(|text| !text.is_empty()) {
        row.insert("session".into(), cut(session, 80).into());
    }

    append_private(&dir, ws, &Value::Object(row))
}

/// Append `row` to `<dir>/<ws>.jsonl` (0600, folder 0700), cut to its newest lines once it passes the size cap.
pub(crate) fn append_private(dir: &Path, ws: &str, row: &Value) -> std::io::Result<()> {
    let file = dir.join(format!("{}.jsonl", file_stem(ws)));

    private_dir(dir)?;

    let mut out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&file)?;

    writeln!(out, "{row}")?;

    if fs::metadata(&file)?.len() > MAX_BYTES {
        let kept = newest_lines(&fs::read_to_string(&file)?, KEEP_BYTES);
        ob_fs::write_atomic_mode(&file, kept.as_bytes(), 0o600)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("/pickup 12", Some("resolving feedback"))]
    #[case("  /overbridge:merge-main", Some("resolving conflicts"))]
    #[case("<command-name>/ship-pr</command-name>", Some("shipping"))]
    #[case("/review-pr", Some("reviewing"))]
    #[case("overbridge watch: CI failed", Some("fixing CI"))]
    #[case("/other", None)]
    #[case("fix the bug", None)]
    #[case("", None)]
    #[case(
        "/pickup u (overbridge watch: CI failed on u)",
        Some("resolving feedback")
    )]
    #[case("/overbridge-review:mob-review", Some("reviewing"))]
    #[case(
        "<command-name>/overbridge:review-pr</command-name>",
        Some("reviewing")
    )]
    #[case("please fix the bug, then /merge-main", None)]
    fn goals(#[case] prompt: &str, #[case] want: Option<&str>) {
        assert_eq!(goal_of(Some(prompt)), want);
    }

    #[test]
    fn a_watch_prompt_marks_the_turn_and_any_other_clears_it() {
        let meta = tempfile::tempdir().unwrap();
        let marker = meta.path().join("agent/w.watch-turn");

        record_watch_turn(meta.path(), "w", Some("overbridge watch: x")).unwrap();
        assert!(marker.exists());
        record_watch_turn(meta.path(), "w", Some("hello")).unwrap();
        assert!(!marker.exists());
    }

    #[test]
    fn human_input_keeps_a_redacted_row_and_skips_the_watch() {
        let meta = tempfile::tempdir().unwrap();
        let file = meta.path().join("human-input/w.jsonl");

        let typed = |prompt, session, at, keep| Typed {
            prompt: Some(prompt),
            session,
            at,
            keep,
        };

        record_human_input(
            meta.path(),
            "w",
            &typed("use token=abc12 now", Some("s1"), 7, true),
        )
        .unwrap();
        record_human_input(
            meta.path(),
            "w",
            &typed("overbridge watch: x", None, 8, true),
        )
        .unwrap();
        record_human_input(meta.path(), "w", &typed("hidden", None, 9, false)).unwrap();
        assert_eq!(
            fs::read_to_string(file).unwrap(),
            "{\"at\":7,\"ws\":\"w\",\"chars\":19,\"text\":\"use token=*** now\",\"session\":\"s1\"}\n"
        );
    }

    #[test]
    fn the_cap_keeps_the_newest_whole_lines() {
        assert_eq!(newest_lines("a\nbb\nccc\n", 7), "bb\nccc\n");
        assert_eq!(newest_lines("a\nbb\n", 100), "a\nbb\n");
    }
}
