//! Whether a patch may be applied at all, and the config and diff it makes: only a plain content change to the root config.yml.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

use crate::failure::Failure;

const PATCH_LIMIT: usize = 64 * 1024;

/// The one file a patch may name.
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

/// The config a patch makes and the diff it makes against the current one.
#[derive(Debug, PartialEq, Eq)]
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

fn first_units(text: &str, limit: usize) -> String {
    let mut used = 0_usize;

    text.chars()
        .take_while(|ch| {
            used = used.saturating_add(ch.len_utf16());
            used <= limit
        })
        .collect()
}

/// Why `patch` may not be applied at all, from its text alone.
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

fn git_in(dir: &Path, args: &[&str]) -> Result<Output, Failure> {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .map_err(|err| Failure::new(err.to_string()))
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
        .map_err(|err| Failure::new(err.to_string()))
}

/// `git apply` of `patch` on a scratch copy of `current`; the message is git's first line.
fn apply(current: &str, patch: &str) -> Result<String, Failure> {
    let dir = scratch()?;
    let body = if patch.ends_with('\n') {
        patch.to_owned()
    } else {
        format!("{patch}\n")
    };

    fs::write(dir.path().join(CONFIG_NAME), current)
        .map_err(|err| Failure::new(err.to_string()))?;
    fs::write(dir.path().join("change.patch"), body)
        .map_err(|err| Failure::new(err.to_string()))?;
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

    if !run.status.success() {
        return Err(Failure::new(first_line(&run.stderr)));
    }

    fs::read_to_string(dir.path().join(CONFIG_NAME)).map_err(|err| Failure::new(err.to_string()))
}

/// A unified diff from `before` to `after`, without git's own header lines.
fn diff(before: &str, after: &str) -> Result<String, Failure> {
    let dir = scratch()?;

    fs::write(dir.path().join("before"), before).map_err(|err| Failure::new(err.to_string()))?;
    fs::write(dir.path().join("after"), after).map_err(|err| Failure::new(err.to_string()))?;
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
    if run.status.code().is_none_or(|code| code > 1) {
        let why = first_line(&run.stderr);

        return Err(Failure::new(if why.is_empty() {
            "git diff failed".to_owned()
        } else {
            why
        }));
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

/// Whether `text` is a valid root config; the message is the parser's.
fn validate(text: &str) -> Result<(), Failure> {
    let parsed =
        ob_config::parse_yaml(text, CONFIG_NAME).map_err(|err| Failure::new(err.to_string()))?;

    ob_config::root_layers_from(Some(&parsed), CONFIG_NAME)
        .map(|_layers| ())
        .map_err(|err| Failure::new(err.to_string()))
}

/// The config the patch would make, checked as a root config, and the diff it makes against `current`.
pub(crate) fn try_patch(current: &str, patch: &str) -> Result<Applied, Failure> {
    if let Some(problem) = patch_problem(patch) {
        return Err(Failure::new(problem));
    }
    let text = apply(current, patch).map_err(|why| {
        Failure::new(format!(
            "the patch does not apply to the current {CONFIG_NAME}: {why}"
        ))
    })?;

    validate(&text)
        .map_err(|why| Failure::new(format!("the result is not a valid root config: {why}")))?;
    if text == current {
        return Err(Failure::new("the patch changes nothing"));
    }
    let shown = diff(current, &text)?;

    Ok(Applied { text, diff: shown })
}
