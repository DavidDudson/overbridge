//! `overbridge logs ls|tail|path [component]`: read-only views of `<meta>/logs`, as `src/logs-cmd.ts` printed them.
//!
//! Nothing falls back: a usage error is `Err(USAGE)` (TypeScript threw it as an uncaught `Error`, so its text was a stack
//! trace), a file that is not UTF-8 is read lossily, and files of one write time and component names are ordered by
//! `locale::compare`, the ASCII reading of `localeCompare`.

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::env::Env;
use crate::locale;

const LEVELS: [&str; 4] = ["error", "warn", "info", "debug"];

const DEFAULT_TAIL_LINES: usize = 50;

const USAGE: &str = "usage: overbridge logs ls | tail [component] [--lines n] [--level error|warn|info|debug] | path [component]";

/// Why a `logs` call failed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The command line is not one of the forms of `USAGE`.
    Usage,
    /// A log file or the clock could not be read; the text says which.
    Read(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Usage => out.write_str(USAGE),
            Self::Read(why) => out.write_str(why),
        }
    }
}

struct LogFile {
    path: PathBuf,
    component: String,
    bytes: u64,
    mtime_ms: f64,
}

struct Opts<'a> {
    lines: usize,
    /// The rank of the level (0 for `error`).
    level: usize,
    component: Option<&'a str>,
}

/// The output of `logs <args>`, or the message of the failure.
///
/// # Errors
///
/// A usage error, or a log file that cannot be read.
pub(crate) fn run(env: &Env, args: &[&str]) -> Result<String, Failure> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| Failure::Read(err.to_string()))?;

    run_at(env, args, now.as_secs_f64() * 1000.0)
}

fn run_at(env: &Env, args: &[&str], now_ms: f64) -> Result<String, Failure> {
    let (sub, rest) = args
        .split_first()
        .map_or_else(|| (None, &[][..]), |(sub, rest)| (Some(*sub), rest));
    let opts = parse(rest)?;
    let dir = env.meta().join("logs");
    let files = list(&dir);
    let lines = match (sub, opts.component) {
        (Some("ls"), None) => ls_lines(&files, now_ms),
        (Some("path"), component) => path_lines(&files, component, &dir),
        (Some("tail"), component) => tail_output(&files, component, &opts)?,
        _ => return Err(Failure::Usage),
    };

    let mut out = String::new();
    for left in &lines {
        out.push_str(left);
        out.push('\n');
    }
    Ok(out)
}

/// `path`: the newest file of the component, or the log folder when there is none.
fn path_lines(files: &[LogFile], component: Option<&str>, dir: &Path) -> Vec<String> {
    let mine = files_of(files, component);

    vec![mine.first().map_or_else(
        || dir.to_string_lossy().into_owned(),
        |newest| newest.path.to_string_lossy().into_owned(),
    )]
}

/// `tail`: the kept lines of the component's files, or a note when it has none.
fn tail_output(
    files: &[LogFile],
    component: Option<&str>,
    opts: &Opts<'_>,
) -> Result<Vec<String>, Failure> {
    let mine = files_of(files, component);

    if !mine.is_empty() {
        return tail_lines(&mine, opts.lines, opts.level);
    }

    Ok(vec![match component {
        Some(named) if !named.is_empty() => format!("no logs for {named}"),
        _ => "no logs yet".to_owned(),
    }])
}

/// ECMAScript's `WhiteSpace` and `LineTerminator`: Rust's `is_whitespace` also takes U+0085, which `Number` does not trim.
const fn is_js_space(ch: char) -> bool {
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

/// An unsigned integer in `radix`, as a number: a count past `u64` is kept as a float, so it still reads as huge.
fn radix_number(digits: &str, radix: u32) -> Option<f64> {
    if digits.is_empty() {
        return None;
    }

    digits.chars().try_fold(0.0_f64, |total, digit| {
        Some(total.mul_add(f64::from(radix), f64::from(digit.to_digit(radix)?)))
    })
}

/// JavaScript's `Number(text)`: trimmed, `0x`/`0o`/`0b` integers, `Infinity`, decimal literals; NaN is `None`.
fn js_number(text: &str) -> Option<f64> {
    let trimmed = text.trim_matches(is_js_space);

    if trimmed.is_empty() {
        return Some(0.0);
    }
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        let lower = trimmed.get(..2).map(str::to_ascii_lowercase);

        if lower.as_deref() == Some(prefix) {
            return trimmed
                .get(2..)
                .and_then(|digits| radix_number(digits, radix));
        }
    }
    match trimmed {
        "Infinity" | "+Infinity" => return Some(f64::INFINITY),
        "-Infinity" => return Some(f64::NEG_INFINITY),
        _ => {}
    }

    trimmed
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'e' | b'E' | b'+' | b'-'))
        .then(|| trimmed.parse::<f64>().ok())
        .flatten()
}

/// `--lines n` (a JavaScript number, floored), `--level l` and at most one component; every other shape is a usage error.
fn parse<'a>(rest: &[&'a str]) -> Result<Opts<'a>, Failure> {
    let mut lines = f64::from(u32::try_from(DEFAULT_TAIL_LINES).unwrap_or(u32::MAX));
    let mut level = LEVELS.len().saturating_sub(1);
    let mut positional = Vec::new();
    let mut it = rest.iter();

    while let Some(&arg) = it.next() {
        match arg {
            "--lines" | "-n" => {
                lines = it
                    .next()
                    .and_then(|value| js_number(value))
                    .unwrap_or(f64::NAN);
            }
            "--level" => {
                let value = it.next().ok_or(Failure::Usage)?;

                level = LEVELS
                    .iter()
                    .position(|left| left == value)
                    .ok_or(Failure::Usage)?;
            }
            _ if arg.starts_with('-') => return Err(Failure::Usage),
            _ => positional.push(arg),
        }
    }
    if lines.partial_cmp(&0.0) != Some(Ordering::Greater) || positional.len() > 1 {
        return Err(Failure::Usage);
    }

    Ok(Opts {
        // a count past usize keeps every line, as `slice(-n)` does
        // a count past usize keeps every line, as `slice(-n)` does; so does one that floors to zero, since `slice(-0)` is `slice(0)`
        lines: if lines.floor() == 0.0 {
            usize::MAX
        } else {
            lines.floor().to_string().parse().unwrap_or(usize::MAX)
        },
        level,
        component: positional.first().copied(),
    })
}

/// The component of `<component>.<session>.<seq>.log` (`componentOfFile`).
fn component_of(name: &str) -> Option<&str> {
    let rest = name.strip_suffix(".log")?;
    let (rest, seq) = rest.rsplit_once('.')?;
    let (component, session) = rest.rsplit_once('.')?;

    (!seq.is_empty()
        && seq.bytes().all(|second| second.is_ascii_digit())
        && !session.is_empty()
        && !component.is_empty())
    .then_some(component)
}

/// Milliseconds since the epoch, negative before it, as `statSync(..).mtimeMs` gives.
fn signed_ms(time: SystemTime) -> f64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => since.as_secs_f64() * 1000.0,
        Err(before) => -(before.duration().as_secs_f64() * 1000.0),
    }
}

/// The log files; a folder that cannot be read, or an entry that cannot be `stat`ed, makes the list empty as in TypeScript.
fn list(dir: &Path) -> Vec<LogFile> {
    try_list(dir).unwrap_or_default()
}

fn try_list(dir: &Path) -> Option<Vec<LogFile>> {
    let mut files = Vec::new();

    for entry in fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(component) = component_of(&name) else {
            continue;
        };
        let meta = fs::metadata(entry.path()).ok()?;

        files.push(LogFile {
            path: entry.path(),
            component: component.to_owned(),
            bytes: meta.len(),
            mtime_ms: signed_ms(meta.modified().ok()?),
        });
    }

    Some(files)
}

/// The files of `component` (all when unset or empty), newest write first; equal write times go by path, last first.
fn files_of<'a>(files: &'a [LogFile], component: Option<&str>) -> Vec<&'a LogFile> {
    let mut mine: Vec<&LogFile> = files
        .iter()
        .filter(|file| component.is_none_or(|named| named.is_empty() || file.component == named))
        .collect();

    mine.sort_by(|left, right| {
        right.mtime_ms.total_cmp(&left.mtime_ms).then_with(|| {
            locale::compare(&right.path.to_string_lossy(), &left.path.to_string_lossy())
        })
    });

    mine
}

/// One line per component: files, size and last write.
fn ls_lines(files: &[LogFile], now_ms: f64) -> Vec<String> {
    if files.is_empty() {
        return vec!["no logs yet".to_owned()];
    }
    let mut by: Vec<(&str, Vec<&LogFile>)> = Vec::new();

    for file in files {
        match by.iter_mut().find(|(named, _)| *named == file.component) {
            Some((_, list)) => list.push(file),
            None => by.push((&file.component, vec![file])),
        }
    }
    by.sort_by(|left, right| locale::compare(left.0, right.0));

    by.iter()
        .map(|(component, list)| {
            let bytes: u64 = list.iter().map(|file| file.bytes).sum();
            let last = list
                .iter()
                .fold(f64::MIN, |newest, file| newest.max(file.mtime_ms));
            // JavaScript's Math.round rounds halves up; toFixed(0) of a multiple of 1/1024 does the same
            let secs = ((now_ms - last) / 1000.0 + 0.5).floor().max(0.0);

            format!(
                "{component:<12} {:>3} files {:>7} KB  last write {secs}s ago",
                list.len(),
                bytes.saturating_add(512) / 1024
            )
        })
        .collect()
}

/// The first `"level":"<word>"` field of a line.
fn level_of(line: &str) -> Option<&str> {
    const KEY: &str = "\"level\":\"";
    let mut from = 0;

    while let Some(idx) = line.get(from..)?.find(KEY) {
        let start = from.saturating_add(idx).saturating_add(KEY.len());
        let rest = line.get(start..)?;
        let word = rest
            .bytes()
            .take_while(|second| second.is_ascii_alphanumeric() || *second == b'_')
            .count();

        if word > 0 && rest.as_bytes().get(word) == Some(&b'"') {
            return rest.get(..word);
        }
        from = from.saturating_add(idx).saturating_add(1);
    }

    None
}

/// A line is kept when it has no level, an unknown one, or one at or above `level`.
fn keep(line: &str, level: usize) -> bool {
    level_of(line)
        .and_then(|lv| LEVELS.iter().position(|left| *left == lv))
        .is_none_or(|rank| rank <= level)
}

/// The last `n` kept lines, oldest first; the files come newest first and are read until enough lines are found.
fn tail_lines(files: &[&LogFile], num: usize, level: usize) -> Result<Vec<String>, Failure> {
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut count = 0_usize;

    for file in files {
        let bytes = fs::read(&file.path)
            .map_err(|err| Failure::Read(format!("{}: {err}", file.path.display())))?;
        let lines: Vec<String> = String::from_utf8_lossy(&bytes)
            .split('\n')
            .filter(|left| !left.is_empty() && keep(left, level))
            .map(str::to_owned)
            .collect();

        count = count.saturating_add(lines.len());
        chunks.push(lines);

        if count >= num {
            break;
        }
    }
    let all: Vec<String> = chunks.into_iter().rev().flatten().collect();
    let skip = all.len().saturating_sub(num);

    Ok(all.into_iter().skip(skip).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::time::Duration;

    const NOW: f64 = 1_000_000_000.0;

    /// A root with these files (name, content, write time in ms before NOW).
    fn root(files: &[(&str, &str, u64)]) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join(".overbridge/logs");
        fs::create_dir_all(&logs).unwrap();

        for (name, text, ago_ms) in files {
            let path = logs.join(name);
            fs::write(&path, text).unwrap();
            let at = UNIX_EPOCH
                .checked_add(Duration::from_millis(
                    1_000_000_000_u64.saturating_sub(*ago_ms),
                ))
                .unwrap();
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(at)
                .unwrap();
        }
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
        };

        (dir, env)
    }

    fn out(env: &Env, args: &[&str]) -> Result<String, Failure> {
        run_at(env, args, NOW)
    }

    #[test]
    fn ls_sums_files_and_rounds_kilobytes_and_seconds() {
        let big = "x".repeat(1536);
        let (_d, env) = root(&[
            ("server.a.1.log", &big, 90_400),
            ("server.a.2.log", "y\n", 5_500),
            ("cli.b.1.log", "z", 0),
        ]);

        assert_eq!(
            out(&env, &["ls"]).unwrap(),
            "cli            1 files       0 KB  last write 0s ago\nserver         2 files       2 KB  last write 6s ago\n"
        );
    }

    #[test]
    fn tail_keeps_the_last_lines_at_or_above_the_level_oldest_first() {
        let (_d, env) = root(&[
            (
                "s.a.1.log",
                "{\"level\":\"info\",\"n\":1}\n{\"level\":\"debug\",\"n\":2}\n",
                20,
            ),
            (
                "s.a.2.log",
                "plain\n\n{\"level\":\"trace\"}\n{\"level\":\"\",\"x\":{\"level\":\"error\"}}\n{\"level\":\"warn\",\"n\":5}\n",
                10,
            ),
        ]);

        assert_eq!(
            out(&env, &["tail", "--level", "warn"]).unwrap(),
            "plain\n{\"level\":\"trace\"}\n{\"level\":\"\",\"x\":{\"level\":\"error\"}}\n{\"level\":\"warn\",\"n\":5}\n"
        );
        assert_eq!(
            out(&env, &["tail", "s", "-n", "2"]).unwrap(),
            "{\"level\":\"\",\"x\":{\"level\":\"error\"}}\n{\"level\":\"warn\",\"n\":5}\n"
        );
    }

    #[test]
    fn path_is_the_newest_file_or_the_folder() {
        let (data, env) = root(&[("a.s.1.log", "", 20), ("a.s.2.log", "", 10)]);
        let logs = data.path().join(".overbridge/logs");

        assert_eq!(
            out(&env, &["path", "a"]).unwrap(),
            format!("{}/a.s.2.log\n", logs.display())
        );
        assert_eq!(
            out(&env, &["path", "none"]).unwrap(),
            format!("{}\n", logs.display())
        );
    }

    #[test]
    fn a_bad_command_line_is_the_usage_message() {
        let (_d, env) = root(&[("a.s.1.log", "x", 5)]);

        for args in [
            &["tail", "--lines", "0"][..],
            &["tail", "--lines", "abc"],
            &["tail", "--lines"],
            &["tail", "--level", "loud"],
            &["tail", "--level"],
            &["tail", "--other"],
            &["tail", "a", "b"],
            &["ls", "a"],
            &["nope"],
            &[],
        ] {
            assert_eq!(out(&env, args), Err(Failure::Usage), "{args:?}");
        }
    }

    #[test]
    fn a_line_count_is_a_javascript_number_floored() {
        let (_d, env) = root(&[("a.s.1.log", "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n", 5)]);

        assert_eq!(
            out(&env, &["tail", "--lines", "1e1"]).unwrap(),
            "2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n"
        );
        assert_eq!(out(&env, &["tail", "-n", " 0x2 "]).unwrap(), "10\n11\n");
        // a count that floors to zero keeps every line, as `slice(-0)` does; U+0085 is not trimmed; a sign after a radix prefix is NaN
        assert_eq!(
            out(&env, &["tail", "-n", "0.5"]).unwrap().lines().count(),
            11
        );
        assert_eq!(out(&env, &["tail", "-n", "\u{85}2"]), Err(Failure::Usage));
        assert_eq!(out(&env, &["tail", "-n", "0x+2"]), Err(Failure::Usage));
        assert_eq!(out(&env, &["tail", "-n", "0b"]), Err(Failure::Usage));
        // past u64 is still a huge count, not a usage error
        assert_eq!(
            out(&env, &["tail", "-n", "0x10000000000000000"])
                .unwrap()
                .lines()
                .count(),
            11
        );
        assert_eq!(out(&env, &["tail", "-n", "1.9"]).unwrap(), "11\n");
        assert_eq!(
            out(&env, &["tail", "-n", "Infinity"])
                .unwrap()
                .lines()
                .count(),
            11
        );
    }

    #[test]
    fn files_of_one_write_time_are_ordered_by_locale_path_last_first() {
        let (data, env) = root(&[
            ("a.s.1.log", "x", 5),
            ("a.s.2.log", "y", 5),
            ("B.s.1.log", "z", 9),
        ]);
        let logs = data.path().join(".overbridge/logs");

        assert_eq!(
            out(&env, &["path", "a"]).unwrap(),
            format!("{}/a.s.2.log\n", logs.display())
        );
        assert_eq!(
            out(&env, &["ls"]).unwrap(),
            "a              2 files       0 KB  last write 0s ago\nB              1 files       0 KB  last write 0s ago\n"
        );
    }

    #[test]
    fn a_non_utf8_file_is_read_lossily() {
        let (data, env) = root(&[("a.s.1.log", "", 5)]);
        fs::write(
            data.path().join(".overbridge/logs/a.s.1.log"),
            [0xff, b'\n', b'k', b'\n'],
        )
        .unwrap();

        assert_eq!(out(&env, &["tail"]).unwrap(), "\u{fffd}\nk\n");
    }

    #[test]
    fn a_write_time_before_the_epoch_is_negative() {
        let before = UNIX_EPOCH - Duration::from_millis(1500);

        assert_eq!(signed_ms(before).to_bits(), (-1500.0_f64).to_bits());
        assert_eq!(
            signed_ms(UNIX_EPOCH + Duration::from_millis(2500)).to_bits(),
            2500.0_f64.to_bits()
        );
    }

    #[test]
    fn component_names_follow_the_file_name_pattern() {
        assert_eq!(component_of("a.b.c.12.log"), Some("a.b"));
        assert_eq!(component_of("server.s.1.log"), Some("server"));
        assert_eq!(component_of("server.s.x.log"), None);
        assert_eq!(component_of("s.1.log"), None);
        assert_eq!(component_of(".s.1.log"), None);
    }
}
