//! The `file:line` places a failed run's output names, and the record that keeps them.

use std::collections::BTreeSet;
use std::io;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_proto::check_output::{self, CheckOutput, CheckProblem};
use ob_shellview::{js, redact_message};
use ob_termtext::{strip_ansi, strip_control};
use regress::Regex;
use serde_json::Map;

/// Places kept from one run.
const PROBLEMS: usize = 50;
/// Last lines kept from one run.
const LINES: usize = 40;
/// Longer lines are not searched for a place.
const LINE_BYTES: usize = 4000;
/// Folders of dependencies and build output, whose frames are no place of the project's.
const FOREIGN: [&str; 3] = ["node_modules", ".venv", "target"];

/// rustc and clippy: the message is the heading above.
static ARROW: LazyLock<Regex> = LazyLock::new(|| js::re(r"^\s*--> (.+?):(\d+):\d+$", ""));
/// tsc: `src/a.ts(3,5): error TS2322: ..`.
static PAREN: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"^\s*([^\s(]+)\((\d+),\d+\):\s*(.*)$", ""));
static PYTHON: LazyLock<Regex> = LazyLock::new(|| js::re(r#"^\s*File "([^"]+)", line (\d+)"#, ""));
/// Any other `path:line[:column]`.
static COLON: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"(/?(?:[\w@~+.\[\]-]+/)*[\w@~+.\[\]-]+\.[A-Za-z]\w*):(\d+)(?::\d+)?",
        "",
    )
});
/// An `ESLint` stylish row, under a line that is the file alone.
static ROW: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"^\s+(\d+):\d+\s+(?:error|warning)\s+(.*)$", ""));
static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"^\s*(?:(?:error|warning)(?:\[\w+\])?:|[\w.]*(?:Error|Exception):)",
        "",
    )
});

/// A place as printed: the path, the line and what was said there.
fn place(
    regex: &Regex,
    line: &str,
) -> Option<(String, u32, std::ops::Range<usize>, Option<String>)> {
    let found = regex.find(line)?;
    let group = |at: usize| found.group(at).and_then(|range| line.get(range));

    Some((
        group(1)?.to_owned(),
        group(2)?.parse().ok()?,
        found.range(),
        group(3).map(str::to_owned),
    ))
}

/// The places `output` names whose file `resolve` knows, in the order printed.
pub(crate) fn problems_of(
    output: &str,
    resolve: &dyn Fn(&str) -> Option<String>,
) -> Vec<CheckProblem> {
    let text = strip_ansi(output);
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let mut heading: Option<&str> = None;
    let mut file: Option<String> = None;
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();

    for (at, line) in lines.iter().enumerate() {
        if found.len() == PROBLEMS {
            break;
        }
        if line.len() > LINE_BYTES {
            continue;
        }
        if HEADING.find(line).is_some() {
            heading = Some(line.trim());
        }
        let row = ROW.find(line).and_then(|hit| {
            let group = |at: usize| hit.group(at).and_then(|range| line.get(range));

            Some((file.clone()?, group(1)?.parse().ok()?, group(2)?.to_owned()))
        });
        let named = row.or_else(|| {
            let (printed, number, range, said) = [&ARROW, &PAREN, &PYTHON, &COLON]
                .into_iter()
                .find_map(|regex| place(regex, line))?;
            let after = said.unwrap_or_else(|| {
                line.get(range.end..)
                    .unwrap_or_default()
                    .trim_start_matches([':', '-', ' ', ')', ']'])
                    .to_owned()
            });
            let below = |wanted: &dyn Fn(&str) -> bool| {
                lines
                    .iter()
                    .skip(at.saturating_add(1))
                    .find(|next| wanted(next))
                    .map(|next| next.trim().to_owned())
            };
            let above = || heading.unwrap_or_else(|| line.trim()).to_owned();
            let message = if PYTHON.find(line).is_some() {
                // a traceback names its error after its frames
                below(&|next| HEADING.find(next).is_some()).unwrap_or_else(above)
            } else if line.contains("panicked at") {
                below(&|next| !next.is_empty()).unwrap_or_default()
            } else if after.is_empty() {
                above()
            } else {
                after
            };

            Some((resolve(&printed)?, number, message))
        });
        // only a line with rows under it can head them, and resolving one reads the disk
        if lines
            .get(at.saturating_add(1))
            .is_some_and(|next| ROW.find(next).is_some())
            && let Some(path) = resolve(line.trim())
        {
            file = Some(path);
        } else if line.is_empty() {
            file = None;
        }
        let Some((path, number, message)) = named else {
            continue;
        };
        let message = redact_message(&strip_control(message.trim()));
        if seen.insert((path.clone(), number, message.clone())) {
            found.push(CheckProblem {
                path,
                line: number,
                message,
                extra: Map::new(),
            });
        }
    }

    found
}

/// `printed` as a path from the canonical `root`, when it is a file of that worktree as seen from `cwd` or `root`.
fn in_worktree(root: &Path, cwd: &Path, printed: &str) -> Option<String> {
    let printed = Path::new(printed);

    [cwd.join(printed), root.join(printed)]
        .into_iter()
        .filter_map(|path| path.canonicalize().ok())
        .filter(|path| path.is_file())
        .find_map(|path| {
            path.strip_prefix(root)
                .ok()
                .filter(|inside| {
                    !inside
                        .components()
                        .any(|part| FOREIGN.iter().any(|name| part.as_os_str() == *name))
                })
                .map(|inside| inside.to_string_lossy().into_owned())
        })
}

/// One line without its secrets, still indented as printed.
fn redacted(line: &str) -> String {
    let line = strip_control(line);
    let rest = line.trim_start();
    let indent = line.strip_suffix(rest).unwrap_or_default();

    format!("{indent}{}", redact_message(rest))
}

fn last_lines(tail: &str) -> Vec<String> {
    let text = strip_ansi(tail);
    let shown: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .scan(false, |in_key, line| {
            let hidden = *in_key || line.contains("-----BEGIN ");
            *in_key = hidden && !line.contains("-----END ");
            Some((!hidden).then_some(line))
        })
        .flatten()
        .filter(|line| !line.is_empty())
        .collect();
    let older = shown.len().saturating_sub(LINES);

    shown.into_iter().skip(older).map(redacted).collect()
}

/// The failed run to keep.
pub(crate) struct Failed<'a> {
    pub at: u64,
    pub repo: &'a str,
    /// The worktree, and the folder the command ran in.
    pub root: &'a Path,
    pub cwd: &'a Path,
    pub output: &'a str,
    pub tail: &'a str,
}

/// Write the run's record under `meta` and prune the workspace to its newest [`check_output::KEPT`] records.
///
/// # Errors
///
/// Returns the error of making the folder or writing the file.
pub(crate) fn keep(meta: &Path, ws: &str, run: &Failed<'_>) -> io::Result<()> {
    let output = if run.output.is_empty() {
        run.tail
    } else {
        run.output
    };
    let record = CheckOutput {
        at: run.at,
        repo: run.repo.to_owned(),
        problems: run.root.canonicalize().map_or_else(
            |_| Vec::new(),
            |root| problems_of(output, &|printed| in_worktree(&root, run.cwd, printed)),
        ),
        lines: last_lines(run.tail),
        extra: Map::new(),
    };
    if record.problems.is_empty() && record.lines.is_empty() {
        return Ok(());
    }
    let folder = check_output::folder(meta, ws);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)?;
    let text = serde_json::to_string(&record)?;
    ob_fs::write_atomic_mode(
        &check_output::file(meta, ws, run.at),
        text.as_bytes(),
        0o600,
    )
    .map_err(io::Error::other)?;
    prune(&folder)
}

fn prune(folder: &Path) -> io::Result<()> {
    let mut kept: Vec<(u64, PathBuf)> = std::fs::read_dir(folder)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter_map(|path| Some((path.file_stem()?.to_str()?.parse().ok()?, path)))
        .collect();
    kept.sort_unstable_by_key(|(at, _)| std::cmp::Reverse(*at));

    kept.iter()
        .skip(check_output::KEPT)
        .try_for_each(|(_, path)| std::fs::remove_file(path))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn known(printed: &str) -> Option<String> {
        matches!(printed, "src/a.rs" | "src/a.ts" | "a.py" | "/w/src/a.js")
            .then(|| printed.trim_start_matches("/w/").to_owned())
    }

    fn places(output: &str) -> Vec<(String, u32, String)> {
        problems_of(output, &known)
            .into_iter()
            .map(|problem| (problem.path, problem.line, problem.message))
            .collect()
    }

    #[rstest]
    #[case::rustc(
        "error[E0308]: mismatched types\n  --> src/a.rs:3:5\n   |",
        "src/a.rs",
        3,
        "error[E0308]: mismatched types"
    )]
    #[case::panic(
        "thread 't' panicked at src/a.rs:9:5:\nassertion failed",
        "src/a.rs",
        9,
        "assertion failed"
    )]
    #[case::tsc(
        "src/a.ts(12,5): error TS2322: not assignable",
        "src/a.ts",
        12,
        "error TS2322: not assignable"
    )]
    #[case::tsc_pretty(
        "\u{1b}[36msrc/a.ts\u{1b}[0m:4:1 - error TS1: bad",
        "src/a.ts",
        4,
        "error TS1: bad"
    )]
    #[case::eslint(
        "/w/src/a.js\n  7:2  error  no-unused-vars",
        "src/a.js",
        7,
        "no-unused-vars"
    )]
    #[case::python(
        "Traceback (most recent call last):\n  File \"a.py\", line 2, in f\n    go()\nValueError: no",
        "a.py",
        2,
        "ValueError: no"
    )]
    #[case::python_dotted(
        "  File \"a.py\", line 2, in f\njson.decoder.JSONDecodeError: empty",
        "a.py",
        2,
        "json.decoder.JSONDecodeError: empty"
    )]
    #[case::js_frame(
        "TypeError: x is undefined\n    at run (src/a.ts:3:5)",
        "src/a.ts",
        3,
        "TypeError: x is undefined"
    )]
    fn a_tool_s_place_is_read(
        #[case] output: &str,
        #[case] path: &str,
        #[case] line: u32,
        #[case] message: &str,
    ) {
        assert_eq!(
            places(output),
            [(path.to_owned(), line, message.to_owned())]
        );
    }

    #[test]
    fn text_that_names_no_file_of_the_worktree_is_no_place() {
        assert_eq!(places("listening on localhost.test:8080\nat gone.rs:1"), []);
    }

    #[test]
    fn a_kept_run_holds_places_and_last_lines_without_secrets() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        std::fs::create_dir_all(root.path().join("pkg"))?;
        std::fs::write(root.path().join("pkg/b.ts"), "")?;
        std::fs::create_dir_all(root.path().join("pkg/node_modules"))?;
        std::fs::write(root.path().join("pkg/node_modules/c.ts"), "")?;
        let meta = root.path().join("meta");
        let cwd = root.path().join("pkg");

        for at in 1..=21 {
            keep(
                &meta,
                "w",
                &Failed {
                    at,
                    repo: "r",
                    root: root.path(),
                    cwd: &cwd,
                    output: "node_modules/c.ts:1\nb.ts(1,1): bad",
                    tail: "password=hunter2\n-----BEGIN KEY-----\nc2VjcmV0\n-----END KEY-----\n    ^^^^",
                },
            )?;
        }

        let text = std::fs::read_to_string(check_output::file(&meta, "w", 21))?;
        let record: CheckOutput = serde_json::from_str(&text)?;
        let places: Vec<_> = record
            .problems
            .iter()
            .map(|one| one.path.as_str())
            .collect();
        assert_eq!(places, ["pkg/b.ts"]);
        assert_eq!(record.lines.last().map(String::as_str), Some("    ^^^^"));
        assert!(!text.contains("hunter2") && !text.contains("c2VjcmV0"));
        assert!(!check_output::file(&meta, "w", 1).exists());
        Ok(())
    }
}
