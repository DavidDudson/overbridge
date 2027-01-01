//! Whether a patch may be applied at all, and the config and diff it makes: only a plain content change to the root config.yml.

use ob_shellview::Vocabulary;
use std::fs;
use std::path::Path;
use std::time::Duration;

use ob_gitrun::{Git, GitBytes};
use tempfile::TempDir;

use crate::failure::Failure;
use crate::view::first_units;

const PATCH_LIMIT: usize = 64 * 1024;

const GIT_LIMIT: Duration = Duration::from_secs(30);

const CONFIG_NAME: &str = "config.yml";

const FORBIDDEN: [&str; 9] = [
    "rename ",
    "copy ",
    "old mode",
    "new mode",
    "deleted file",
    "new file",
    "GIT binary",
    "Binary files",
    "similarity index",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Applied {
    pub(crate) text: String,
    pub(crate) diff: String,
}

fn names_other_file(header: &str) -> Option<String> {
    let path = header
        .get(4..)
        .unwrap_or_default()
        .split('\t')
        .next()
        .unwrap_or_default()
        .trim();

    if path == format!("a/{CONFIG_NAME}")
        || path == format!("b/{CONFIG_NAME}")
        || path == CONFIG_NAME
    {
        return None;
    }

    Some(format!(
        "the patch names {}: it may only change {CONFIG_NAME}",
        serde_json::to_string(path).unwrap_or_default()
    ))
}

/// Judged from the text alone.
pub(crate) fn patch_problem(patch: &str) -> Option<String> {
    if patch.trim().is_empty() {
        return Some("the patch is empty".to_owned());
    }
    if patch.encode_utf16().count() > PATCH_LIMIT {
        return Some(format!("the patch is over {} KiB", PATCH_LIMIT / 1024));
    }
    if patch.contains('\0') {
        return Some("the patch has a NUL byte".to_owned());
    }
    let headers: Vec<&str> = patch
        .split('\n')
        .filter(|row| row.starts_with("--- ") || row.starts_with("+++ "))
        .collect();

    if headers.is_empty() || !headers.len().is_multiple_of(2) {
        return Some("the patch has no file headers".to_owned());
    }
    if let Some(problem) = headers.iter().find_map(|header| names_other_file(header)) {
        return Some(problem);
    }

    patch
        .split('\n')
        .find(|row| FORBIDDEN.iter().any(|start| row.starts_with(start)))
        .map(|row| {
            format!(
                "the patch is not a plain content change ({})",
                first_units(row, 40)
            )
        })
}

fn git_in(dir: &Path, args: &[&str]) -> Result<GitBytes, Failure> {
    Git::new()
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output(GIT_LIMIT)
        .map_err(|err| Failure::unfinished(err.to_string()))
}

fn first_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim()
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn scratch() -> Result<TempDir, Failure> {
    tempfile::Builder::new()
        .prefix("guard-patch-")
        .tempdir()
        .map_err(|err| Failure::unfinished(err.to_string()))
}

/// What git says, with exit 128, about a patch it cannot read.
const MALFORMED: [&str; 3] = [
    "corrupt patch",
    "No valid patches",
    "patch fragment without header",
];

/// Only a judgement on the patch is final: exit 1, or a malformed patch. Any other exit may be git
/// failing around it, such as on a full disk.
fn refusal(code: Option<i32>, stderr: &[u8]) -> Failure {
    let said = String::from_utf8_lossy(stderr);
    let why = first_line(stderr);

    if code == Some(1) || MALFORMED.iter().any(|message| said.contains(message)) {
        Failure::new(why)
    } else {
        Failure::unfinished(why)
    }
}

/// The error is git's first line.
fn apply(current: &str, patch: &str) -> Result<String, Failure> {
    let dir = scratch()?;
    let body = if patch.ends_with('\n') {
        patch.to_owned()
    } else {
        format!("{patch}\n")
    };

    fs::write(dir.path().join(CONFIG_NAME), current)
        .map_err(|err| Failure::unfinished(err.to_string()))?;
    fs::write(dir.path().join("change.patch"), body)
        .map_err(|err| Failure::unfinished(err.to_string()))?;
    let run = git_in(
        dir.path(),
        &[
            "apply",
            "--recount",
            "--unsafe-paths",
            "--directory",
            ".",
            "--whitespace=nowarn",
            "change.patch",
        ],
    )?;

    if !run.ok {
        return Err(refusal(run.code, &run.stderr));
    }

    fs::read_to_string(dir.path().join(CONFIG_NAME))
        .map_err(|err| Failure::unfinished(err.to_string()))
}

/// Without git's header lines.
fn diff(before: &str, after: &str) -> Result<String, Failure> {
    let dir = scratch()?;

    fs::write(dir.path().join("before"), before)
        .map_err(|err| Failure::unfinished(err.to_string()))?;
    fs::write(dir.path().join("after"), after)
        .map_err(|err| Failure::unfinished(err.to_string()))?;
    let run = git_in(
        dir.path(),
        &[
            "diff",
            "--no-index",
            "--no-color",
            "--no-ext-diff",
            "--",
            "before",
            "after",
        ],
    )?;

    // exit 1 means the files differ; anything higher is a failure
    if run.code.is_none_or(|code| code > 1) {
        let why = first_line(&run.stderr);

        let text = if why.is_empty() {
            "git diff failed".to_owned()
        } else {
            why
        };

        return Err(Failure::unfinished(text));
    }
    let text = String::from_utf8_lossy(&run.stdout)
        .split('\n')
        .filter(|row| !row.starts_with("diff --git") && !row.starts_with("index "))
        .collect::<Vec<_>>()
        .join("\n");

    if text.trim().is_empty() {
        return Err(Failure::new("git diff printed nothing"));
    }

    Ok(text)
}

/// The error is the parser's message.
pub(crate) fn validate(text: &str, vocabulary: Vocabulary) -> Result<(), Failure> {
    let parsed =
        ob_config::parse_yaml(text, CONFIG_NAME).map_err(|err| Failure::new(err.to_string()))?;

    ob_config::root_layers_from(Some(&parsed), CONFIG_NAME, vocabulary)
        .map(|_layers| ())
        .map_err(|err| Failure::new(err.to_string()))
}

pub(crate) fn try_patch(
    current: &str,
    patch: &str,
    vocabulary: Vocabulary,
) -> Result<Applied, Failure> {
    if let Some(problem) = patch_problem(patch) {
        return Err(Failure::new(problem));
    }
    let text = apply(current, patch).map_err(|why| Failure {
        text: format!("the patch does not apply to the current {CONFIG_NAME}: {why}"),
        ..why
    })?;

    validate(&text, vocabulary)
        .map_err(|why| Failure::new(format!("the result is not a valid root config: {why}")))?;
    if text == current {
        return Err(Failure::new("the patch changes nothing"));
    }
    let shown = diff(current, &text)?;

    Ok(Applied { text, diff: shown })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::does_not_apply(Some(1), "error: patch failed: config.yml:1", false)]
    #[case::corrupt(Some(128), "error: corrupt patch at line 4", false)]
    #[case::empty(Some(128), "error: No valid patches in input", false)]
    #[case::headless(
        Some(128),
        "warning: recount\nerror: patch fragment without header",
        false
    )]
    #[case::fatal(
        Some(128),
        "fatal: unable to write file: No space left on device",
        true
    )]
    #[case::killed(None, "", true)]
    fn only_a_judgement_on_the_patch_is_final(
        #[case] code: Option<i32>,
        #[case] why: &str,
        #[case] unfinished: bool,
    ) {
        assert_eq!(refusal(code, why.as_bytes()).unfinished, unfinished);
    }
}
