//! A `Poll` result that fills the context: the nudge after an empty Poll repeated and after a large result. `overbridge history --by calls --tool poll`
//! counts both (`empty`, and the tokens the Polls added). The state is one small file per workspace; any file error means no advice.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::util::plain_dir;

/// A Poll result shorter than this is only the event wrapper around nothing (about 340 characters).
const EMPTY_BELOW: usize = 400;

/// A Poll result of at least this many characters earns the large-result advice.
const LARGE_AT: usize = 3_000;

/// Empty Polls in a row before the advice.
const EMPTY_RUN: u64 = 2;

/// The large-result advice repeats no sooner than this.
const LARGE_EVERY_MS: u64 = 10 * 60_000;

const EMPTY_ADVICE: &str = "Two Polls in a row came back empty. End the turn: a finished script, check or watch delivers its result to this session and wakes you. Call Poll again only when a result you started is due.";

const LARGE_ADVICE: &str = "That Poll result was large and stays in your context. Return preview(out, 1500) or a count from the script. Or write the output to the scratchpad and Read the lines you need.";

fn read(file: &Path) -> (u64, u64) {
    let state: Value = fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let field = |key: &str| state.get(key).and_then(Value::as_u64).unwrap_or(0);

    (field("empties"), field("largeAt"))
}

fn write(file: &Path, empties: u64, large_at: u64) -> Option<()> {
    plain_dir(file.parent()?).ok()?;
    fs::write(
        file,
        json!({"empties": empties, "largeAt": large_at}).to_string(),
    )
    .ok()
}

/// The hook's decision for one event; `size` is the characters of a finished Poll's result and `now` epoch milliseconds.
pub(crate) fn poll_advice_for(
    event: &str,
    tool: Option<&str>,
    size: Option<usize>,
    file: &Path,
    now: u64,
) -> Option<String> {
    if matches!(event, "UserPromptSubmit" | "Stop") {
        drop(fs::remove_file(file));
        return None;
    }
    if event != "PostToolUse" || tool != Some("Poll") {
        return None;
    }

    let size = size?;
    let (empties, large_at) = read(file);

    if size < EMPTY_BELOW {
        let run = empties.saturating_add(1);

        write(file, run, large_at)?;
        return (run == EMPTY_RUN).then(|| EMPTY_ADVICE.to_owned());
    }

    let advise = size >= LARGE_AT && now.saturating_sub(large_at) >= LARGE_EVERY_MS;

    write(file, 0, if advise { now } else { large_at })?;
    advise.then(|| LARGE_ADVICE.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, size: usize, now: u64) -> Option<String> {
        poll_advice_for(
            "PostToolUse",
            Some("Poll"),
            Some(size),
            &dir.join("w.json"),
            now,
        )
    }

    #[test]
    fn second_empty_poll_in_a_row_advises_once() {
        let dir = tempfile::tempdir().unwrap();
        let got: Vec<bool> = [340, 340, 340, 5000, 340, 340]
            .into_iter()
            .zip(1_000_000_u64..)
            .map(|(size, now)| run(dir.path(), size, now).is_some())
            .collect();

        assert_eq!(got, [false, true, false, true, false, true]);
    }

    #[test]
    fn large_result_advises_once_per_window() {
        let dir = tempfile::tempdir().unwrap();
        let at = |now| run(dir.path(), 9000, now).is_some();

        assert_eq!(
            [at(1_000_000), at(1_000_001), at(1_000_000 + LARGE_EVERY_MS)],
            [true, false, true]
        );
    }

    #[test]
    fn other_calls_and_small_payloads_are_quiet() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(
            poll_advice_for(
                "PostToolUse",
                Some("REPL"),
                Some(9000),
                &dir.path().join("w.json"),
                1
            ),
            None
        );
        assert_eq!(run(dir.path(), 2999, 1), None);
    }
}
