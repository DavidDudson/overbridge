//! `overbridge logs ls|tail|path [component]`: read-only views of `<meta>/logs`, as `src/logs-cmd.ts` prints them.
//!
//! Anything TypeScript would word as a usage error, or whose order or text depends on something not read here (a
//! name `localeCompare` might order differently, two files with one write time, a file that is not UTF-8), is None.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::env::Env;

const LEVELS: [&str; 4] = ["error", "warn", "info", "debug"];

const DEFAULT_TAIL_LINES: usize = 50;

/// A file with more lines than this makes TypeScript spread them into one call, which can overflow its stack.
const MAX_FILE_LINES: usize = 100_000;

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

/// The output of `logs <args>`, or None when TypeScript must run it.
#[must_use]
pub fn run(env: &Env, args: &[&str]) -> Option<String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;

    run_at(env, args, now.as_secs_f64() * 1000.0)
}

fn run_at(env: &Env, args: &[&str], now_ms: f64) -> Option<String> {
    let (sub, rest) = args.split_first()?;
    let opts = parse(rest)?;
    let meta = env.meta();

    // TypeScript renames a legacy `.ws` folder as it resolves the meta folder
    if !meta.exists() && env.root.join(".ws").exists() {
        return None;
    }
    let dir = meta.join("logs");
    let files = list(&dir)?;
    let lines = match (*sub, opts.component) {
        ("ls", None) => ls_lines(&files, now_ms)?,
        ("path", component) => path_lines(&files, component, &dir)?,
        ("tail", component) => tail_output(&files, component, &opts)?,
        _ => return None,
    };

    let mut out = String::new();
    for left in &lines {
        out.push_str(left);
        out.push('\n');
    }
    Some(out)
}

/// `path`: the newest file of the component, or the log folder when there is none.
fn path_lines(
    files: &[LogFile],
    component: Option<&str>,
    dir: &std::path::Path,
) -> Option<Vec<String>> {
    let mine = files_of(files, component)?;

    Some(vec![match mine.first() {
        Some(newest) => newest.path.to_str()?.to_owned(),
        None => dir.to_str()?.to_owned(),
    }])
}

/// `tail`: the kept lines of the component's files, or a note when it has none.
fn tail_output(files: &[LogFile], component: Option<&str>, opts: &Opts<'_>) -> Option<Vec<String>> {
    let mine = files_of(files, component)?;

    if !mine.is_empty() {
        return tail_lines(&mine, opts.lines, opts.level);
    }

    Some(vec![match component {
        Some(ch) if !ch.is_empty() => format!("no logs for {ch}"),
        _ => "no logs yet".to_owned(),
    }])
}

/// `--lines n` (digits only), `--level l` and at most one component; every other shape is a usage error or odd.
fn parse<'a>(rest: &[&'a str]) -> Option<Opts<'a>> {
    let mut lines = DEFAULT_TAIL_LINES;
    let mut level = LEVELS.len().saturating_sub(1);
    let mut positional = Vec::new();
    let mut it = rest.iter();

    while let Some(&arg) = it.next() {
        match arg {
            "--lines" | "-n" => {
                let value = *it.next()?;

                if value.is_empty() || !value.bytes().all(|second| second.is_ascii_digit()) {
                    return None;
                }
                lines = value.parse().unwrap_or(usize::MAX);
            }
            "--level" => {
                let value = *it.next()?;

                level = LEVELS.iter().position(|left| *left == value)?;
            }
            _ if arg.starts_with('-') => return None,
            _ => positional.push(arg),
        }
    }
    if lines == 0 || positional.len() > 1 {
        return None;
    }

    Some(Opts {
        lines,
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

fn list(dir: &std::path::Path) -> Option<Vec<LogFile>> {
    let entries = match fs::read_dir(dir) {
        Ok(err) => err,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    let mut files = Vec::new();

    for entry in entries {
        let entry = entry.ok()?;
        let name = entry.file_name().into_string().ok()?;
        let Some(component) = component_of(&name) else {
            continue;
        };

        if name.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
            return None;
        }
        let meta = fs::metadata(entry.path()).ok()?;

        if !meta.is_file() {
            return None;
        }
        let since = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;

        files.push(LogFile {
            path: entry.path(),
            component: component.to_owned(),
            bytes: meta.len(),
            mtime_ms: since.as_secs_f64() * 1000.0,
        });
    }

    Some(files)
}

/// The files of `component` (all when unset or empty), newest write first; None when two share a write time, which
/// TypeScript breaks by `localeCompare` on the path.
fn files_of<'a>(files: &'a [LogFile], component: Option<&str>) -> Option<Vec<&'a LogFile>> {
    let mut mine: Vec<&LogFile> = files
        .iter()
        .filter(|file| component.is_none_or(|ch| ch.is_empty() || file.component == ch))
        .collect();

    mine.sort_by(|arg, second| second.mtime_ms.total_cmp(&arg.mtime_ms));

    mine.windows(2)
        .all(|ws| ws.first().map(|file| file.mtime_ms) != ws.get(1).map(|file| file.mtime_ms))
        .then_some(mine)
}

/// One line per component: files, size and last write.
fn ls_lines(files: &[LogFile], now_ms: f64) -> Option<Vec<String>> {
    if files.is_empty() {
        return Some(vec!["no logs yet".to_owned()]);
    }
    let mut by: Vec<(&str, Vec<&LogFile>)> = Vec::new();

    for file in files {
        // letters, digits and "-" in lower case order the same in `localeCompare` as by byte
        if file.component.is_empty()
            || !file.component.bytes().all(|second| {
                second.is_ascii_lowercase() || second.is_ascii_digit() || second == b'-'
            })
        {
            return None;
        }
        match by.iter_mut().find(|(ch, _)| *ch == file.component) {
            Some((_, list)) => list.push(file),
            None => by.push((&file.component, vec![file])),
        }
    }
    by.sort_by(|arg, second| arg.0.cmp(second.0));

    Some(
        by.iter()
            .map(|(component, list)| {
                let bytes: u64 = list.iter().map(|file| file.bytes).sum();
                let last = list
                    .iter()
                    .fold(f64::MIN, |msg, file| msg.max(file.mtime_ms));
                // JavaScript's Math.round rounds halves up; toFixed(0) of a multiple of 1/1024 does the same
                let secs = ((now_ms - last) / 1000.0 + 0.5).floor().max(0.0);

                format!(
                    "{component:<12} {:>3} files {:>7} KB  last write {secs}s ago",
                    list.len(),
                    bytes.saturating_add(512) / 1024
                )
            })
            .collect(),
    )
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
fn tail_lines(files: &[&LogFile], num: usize, level: usize) -> Option<Vec<String>> {
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut count = 0_usize;

    for file in files {
        let text = String::from_utf8(fs::read(&file.path).ok()?).ok()?;

        if text.split('\n').count() > MAX_FILE_LINES {
            return None;
        }
        let lines: Vec<String> = text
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

    Some(all.into_iter().skip(skip).collect())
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

    fn out(env: &Env, args: &[&str]) -> Option<String> {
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
    fn what_typescript_words_or_orders_by_locale_is_left_to_it() {
        let (_d, env) = root(&[
            ("a.s.1.log", "x", 5),
            ("a.s.2.log", "y", 5),
            ("B.s.1.log", "z", 9),
        ]);

        for args in [
            &["ls"][..],
            &["tail", "a"],
            &["path", "a"],
            &["tail", "--lines", "0"],
            &["tail", "--lines", "1e1"],
            &["tail", "--level", "loud"],
            &["tail", "--other"],
            &["tail", "a", "b"],
            &["ls", "a"],
            &["nope"],
            &[],
        ] {
            assert_eq!(out(&env, args), None, "{args:?}");
        }
    }

    #[test]
    fn a_non_utf8_file_is_left_to_typescript() {
        let (data, env) = root(&[("a.s.1.log", "", 5)]);
        fs::write(
            data.path().join(".overbridge/logs/a.s.1.log"),
            [0xff, b'\n'],
        )
        .unwrap();

        assert_eq!(out(&env, &["tail"]), None);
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
