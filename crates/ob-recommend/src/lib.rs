//! The end-of-work comment step, `comment-recommend table|apply`, as library code for the `comment_recommend_*` tools: it
//! reads proposed comments from a JSON file, caps them per file, prints the numbered table and inserts the chosen ones. There is
//! no CLI subcommand; the MCP server calls `run`. Replies are the JSON lines the TypeScript command printed.

mod failure;
mod family;
mod insert;
mod patches;
mod proposal;
mod text;

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::failure::Failure;
use crate::insert::insert_comments;
pub use crate::patches::{CommentPatch, PatchError, Patches, comment_patches};
use crate::proposal::{
    MAX_PER_FILE, Row, RowOut, pick, problem_with, read_proposals, render_table, rows_of,
};

const USAGE: &str = "usage: overbridge comment-recommend table <proposals.json>\n       overbridge comment-recommend apply <proposals.json> (--all | --pick 1,3)";

/// What the step prints and how it exits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The exit code.
    pub code: i32,
    /// What it writes to stdout.
    pub stdout: String,
    /// What it writes to stderr.
    pub stderr: String,
}

impl Reply {
    fn json(code: i32, body: &impl Serialize) -> Self {
        Self {
            code,
            stdout: format!("{}\n", serde_json::to_string(body).unwrap_or_default()),
            stderr: String::new(),
        }
    }

    fn failed(failure: &Failure) -> Self {
        Self {
            code: 1,
            stdout: String::new(),
            stderr: format!("overbridge: {}\n", failure.0),
        }
    }
}

#[derive(Serialize)]
struct Refused<'msg> {
    ok: bool,
    error: &'msg str,
    #[serde(skip_serializing_if = "Option::is_none")]
    problems: Option<&'msg [String]>,
}

#[derive(Serialize)]
struct Table<'row> {
    ok: bool,
    rows: Vec<RowOut<'row>>,
    dropped: usize,
    #[serde(rename = "table")]
    markdown: String,
}

#[derive(Serialize)]
struct Applied {
    ok: bool,
    #[serde(rename = "applied")]
    ids: Vec<usize>,
    files: Vec<String>,
}

/// Which rows `apply` writes.
enum Choice {
    All,
    Ids(Vec<i64>),
}

fn choice_of(flags: &[String]) -> Result<Choice, Failure> {
    let all = flags.iter().any(|flag| flag == "--all");
    let picked = flags.iter().position(|flag| flag == "--pick");

    if all == picked.is_some() {
        return Err(format!("apply takes --all or --pick, not both or neither\n{USAGE}").into());
    }

    let Some(index) = picked else {
        return Ok(Choice::All);
    };
    let value = flags
        .get(index.saturating_add(1))
        .map_or("", String::as_str);
    let ids: Vec<i64> = value
        .split(',')
        .map(text::js_trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            row_number(part)
                .ok_or_else(|| Failure::from("--pick takes row numbers, such as 1,3".to_owned()))
        })
        .collect::<Result<_, _>>()?;

    Ok(Choice::Ids(ids))
}

/// A row number as JavaScript's `Number` reads it, when that is a whole number: `1`, `1.0` and `1e0` all pick row 1.
fn row_number(part: &str) -> Option<i64> {
    let number: f64 = part.parse().ok()?;

    if !number.is_finite() || number.fract() != 0.0 || number.abs() > 9e15 {
        return None;
    }

    format!("{number:.0}").parse().ok()
}

struct Command<'arg> {
    verb: &'arg str,
    file: &'arg str,
    flags: Vec<String>,
}

/// Splits the words into the verb, the file and the flags, wherever the flags stand (the MCP server puts them first).
fn parse(args: &[String]) -> Option<Command<'_>> {
    let mut positionals: Vec<&String> = Vec::new();
    let mut flags: Vec<String> = Vec::new();
    let mut words = args.iter();

    while let Some(word) = words.next() {
        if word == "--pick" {
            flags.push(word.clone());
            flags.extend(words.next().cloned());
        } else if word.starts_with("--") {
            flags.push(word.clone());
        } else {
            positionals.push(word);
        }
    }

    match positionals.as_slice() {
        [verb, file] if *verb == "table" || *verb == "apply" => Some(Command {
            verb: verb.as_str(),
            file: file.as_str(),
            flags,
        }),
        _ => None,
    }
}

/// Runs `comment-recommend <table|apply> <proposals.json> [--all | --pick 1,3]` in `cwd`.
///
/// `comments_gated` is whether code comments need the user's approval here; when they do not, the step refuses (exit 1) and touches nothing.
#[must_use]
pub fn run(args: &[String], comments_gated: bool, cwd: &Path) -> Reply {
    let Some(command) = parse(args) else {
        return Reply::failed(&Failure(USAGE.to_owned()));
    };

    if !comments_gated {
        return Reply::json(
            1,
            &Refused {
                ok: false,
                error: "comments need no approval in this workspace (agent.approvals), so this step does not run",
                problems: None,
            },
        );
    }

    answer(&command, cwd).unwrap_or_else(|failure| Reply::failed(&failure))
}

fn answer(command: &Command<'_>, cwd: &Path) -> Result<Reply, Failure> {
    let proposals = read_proposals(&cwd.join(command.file))?;
    let capped = rows_of(proposals, MAX_PER_FILE);
    let problems: Vec<String> = capped
        .rows
        .iter()
        .filter_map(|row| problem_with(&row.proposal))
        .collect();

    if !problems.is_empty() {
        return Ok(Reply::json(
            1,
            &Refused {
                ok: false,
                error: "unusable proposals",
                problems: Some(&problems),
            },
        ));
    }

    if command.verb == "table" {
        return Ok(Reply::json(
            0,
            &Table {
                ok: true,
                rows: capped.rows.iter().map(Row::out).collect(),
                dropped: capped.dropped,
                markdown: render_table(&capped.rows),
            },
        ));
    }

    let chosen = match choice_of(&command.flags)? {
        Choice::All => capped.rows,
        Choice::Ids(ids) => pick(&capped.rows, &ids)?,
    };

    apply(cwd, &chosen)
}

fn apply(cwd: &Path, chosen: &[Row]) -> Result<Reply, Failure> {
    let mut files: Vec<String> = Vec::new();

    for row in chosen {
        if !files.contains(&row.proposal.file) {
            files.push(row.proposal.file.clone());
        }
    }

    // read and compute every file before writing any, so a bad line leaves the tree untouched
    let mut next: Vec<(PathBuf, String)> = Vec::new();

    for file in &files {
        let path = cwd.join(file);

        if !path.exists() {
            return Err(format!("{file}: no such file").into());
        }

        if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_symlink()) {
            return Err(format!("{file}: a symlink, so no comment is written through it").into());
        }

        let source = fs::read(&path).map_err(|err| Failure::from(format!("{file}: {err}")))?;

        next.push((
            path,
            insert_comments(&String::from_utf8_lossy(&source), file, chosen)?,
        ));
    }

    let mut written: Vec<&str> = Vec::new();

    for ((path, body), file) in next.iter().zip(&files) {
        fs::write(path, body).map_err(|err| {
            let done = if written.is_empty() {
                "no files".to_owned()
            } else {
                written.join(", ")
            };

            Failure::from(format!("write failed after {done}: {err}"))
        })?;
        written.push(file);
    }

    Ok(Reply::json(
        0,
        &Applied {
            ok: true,
            ids: chosen.iter().map(|row| row.id).collect(),
            files,
        },
    ))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn flags_may_come_before_or_after_the_file() {
        let table = [
            ("apply p.json --all", "apply", "p.json", vec!["--all"]),
            ("apply --all p.json", "apply", "p.json", vec!["--all"]),
            (
                "apply --pick 1,3 p.json",
                "apply",
                "p.json",
                vec!["--pick", "1,3"],
            ),
            (
                "apply p.json --pick 1,3",
                "apply",
                "p.json",
                vec!["--pick", "1,3"],
            ),
            ("table p.json", "table", "p.json", vec![]),
        ];

        for (given, verb, file, flags) in table {
            let args = words(given);
            let parsed = parse(&args).map(|command| (command.verb, command.file, command.flags));

            assert_eq!(
                parsed,
                Some((
                    verb,
                    file,
                    flags.iter().map(|flag| (*flag).to_owned()).collect()
                )),
                "{given}"
            );
        }
        assert!(parse(&words("apply --all")).is_none());
        assert!(parse(&words("edit p.json")).is_none());
    }

    #[test]
    fn a_row_number_reads_as_javascript_reads_a_whole_number() {
        let table = [
            ("1", Some(1)),
            ("1.0", Some(1)),
            ("1e0", Some(1)),
            ("3E0", Some(3)),
            ("1.5", None),
            ("x", None),
            ("inf", None),
            ("NaN", None),
        ];

        for (given, want) in table {
            assert_eq!(row_number(given), want, "{given}");
        }
    }
}
