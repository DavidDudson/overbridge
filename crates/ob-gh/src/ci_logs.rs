//! The failing step output of a CI run, trimmed: the trimmer, the render, the
//! cache of finished logs under `<meta>/ci-logs` and the `gh run view` reads. `pr context` reads a failing check's log through it.
//!
//! A job id is unique per attempt, so a failed job's log never changes and is cached by job id. A run id is reused by a rerun, so a
//! run's log is keyed by run id and attempt, and only once the run is complete.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use crate::context::LogTarget;
use crate::is_rate_limited;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Lines kept per step in the cache, so a later tail up to this still has them.
pub(crate) const KEPT_LINES: usize = 400;
/// Steps shown in one reply.
const MAX_SECTIONS: usize = 6;
/// Logs kept in the cache.
const KEPT_FILES: usize = 300;
/// How long one `gh` read may run.
const GH_LIMIT: Duration = Duration::from_secs(60);

/// One failing step of a log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub job: String,
    pub step: String,
    /// The last lines of the step, cleaned.
    pub lines: Vec<String>,
    /// Lines the step had before the cut.
    pub total: usize,
}

/// The length of the colour code or cursor sequence at the start of `rest`.
fn ansi_len(rest: &[u8]) -> Option<usize> {
    if rest.get(1) != Some(&b'[') {
        return None;
    }
    let mut at = 2;

    while rest
        .get(at)
        .is_some_and(|byte| byte.is_ascii_digit() || matches!(byte, b';' | b'?'))
    {
        at = at.saturating_add(1);
    }
    while rest
        .get(at)
        .is_some_and(|byte| (0x20..=0x2f).contains(byte))
    {
        at = at.saturating_add(1);
    }

    rest.get(at)
        .filter(|byte| (0x40..=0x7e).contains(*byte))
        .map(|_| at.saturating_add(1))
}

fn strip_ansi(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut kept = Vec::with_capacity(bytes.len());
    let mut at = 0;

    while let Some(&byte) = bytes.get(at) {
        if byte == 0x1b
            && let Some(len) = bytes.get(at..).and_then(ansi_len)
        {
            at = at.saturating_add(len);
            continue;
        }
        kept.push(byte);
        at = at.saturating_add(1);
    }

    String::from_utf8_lossy(&kept).into_owned()
}

/// The length of the runner's `2026-01-02T03:04:05.678Z ` stamp at the start of `text`.
fn stamp_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    let digits = |from: usize, count: usize| {
        (from..from.saturating_add(count)).all(|at| bytes.get(at).is_some_and(u8::is_ascii_digit))
    };
    let shape = digits(0, 4)
        && bytes.get(4) == Some(&b'-')
        && digits(5, 2)
        && bytes.get(7) == Some(&b'-')
        && digits(8, 2)
        && bytes.get(10) == Some(&b'T');

    if !shape {
        return 0;
    }
    let mut at = 11;

    while bytes
        .get(at)
        .is_some_and(|byte| byte.is_ascii_digit() || matches!(byte, b':' | b'.'))
    {
        at = at.saturating_add(1);
    }
    if at == 11 || bytes.get(at) != Some(&b'Z') {
        return 0;
    }
    at = at.saturating_add(1);

    if bytes.get(at) == Some(&b' ') {
        at = at.saturating_add(1);
    }

    at
}

/// One log line without colour codes, the runner's timestamp or the `##[...]` command markers; none for a line to drop.
pub(crate) fn clean_line(raw: &str) -> Option<String> {
    let bare = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let plain = strip_ansi(bare).replace('\r', "");
    let line = plain.get(stamp_len(&plain)..).unwrap_or_default();

    if [
        "##[group]",
        "##[endgroup]",
        "##[add-matcher]",
        "##[remove-matcher]",
    ]
    .iter()
    .any(|marker| line.starts_with(marker))
    {
        return None;
    }
    let marked = line.strip_prefix("##[error]").map_or_else(
        || {
            line.strip_prefix("##[warning]")
                .map_or_else(|| line.to_owned(), |rest| format!("warning: {rest}"))
        },
        |rest| format!("error: {rest}"),
    );

    Some(marked.trim_end().to_owned())
}

/// Squeeze blank runs and repeated identical lines (`(xN)`), then keep the last `keep`.
fn tidy(lines: &[String], keep: usize) -> (Vec<String>, usize) {
    let mut out: Vec<String> = Vec::new();
    let mut repeats = 1_usize;
    let mark = |out: &mut Vec<String>, repeats: usize| {
        if repeats > 1
            && let Some(last) = out.last_mut()
        {
            *last = format!("{last} (x{repeats})");
        }
    };

    for line in lines {
        let prev = out.last();

        if line.is_empty() && prev.is_none_or(String::is_empty) {
            continue;
        }
        if !line.is_empty() && prev == Some(line) {
            repeats = usize::saturating_add(repeats, 1);
            continue;
        }
        mark(&mut out, repeats);
        repeats = 1;
        out.push(line.clone());
    }
    mark(&mut out, repeats);
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    let total = out.len();
    let from = total.saturating_sub(keep);

    (out.split_off(from), total)
}

/// Parse `gh run view --log-failed` output (job TAB step TAB line) into one section per failing step, in order. A line with no
/// tabs joins the section before it.
pub(crate) fn parse_failed_log(raw: &str, keep: usize) -> Vec<Section> {
    let mut order: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut last: Option<String> = None;

    for row in raw.split('\n').filter(|row| !row.is_empty()) {
        let parts: Vec<&str> = row.split('\t').collect();
        let tabbed = parts.len() >= 3;
        let (job, step) = match parts.as_slice() {
            [job, step, ..] if tabbed => ((*job).to_owned(), (*step).to_owned()),
            _ => (String::new(), String::new()),
        };
        let key = if tabbed {
            format!("{job}\t{step}")
        } else {
            last.clone().unwrap_or_else(|| "\t".to_owned())
        };
        let joined = parts.get(2..).unwrap_or_default().join("\t");
        let Some(text) = clean_line(if tabbed { &joined } else { row }) else {
            continue;
        };

        if let Some(found) = index.get(&key).and_then(|at| order.get_mut(*at)) {
            found.2.push(text);
        } else {
            index.insert(key.clone(), order.len());
            order.push((job, step, vec![text]));
        }
        last = Some(key);
    }

    order
        .into_iter()
        .filter_map(|(job, step, lines)| {
            let (lines, total) = tidy(&lines, keep);

            (!lines.is_empty()).then_some(Section {
                job,
                step,
                lines,
                total,
            })
        })
        .collect()
}

/// The text `ci logs` prints for sections: step header, then the last `tail` lines of each.
#[must_use]
pub(crate) fn render_sections(sections: &[Section], tail: usize) -> String {
    let mut blocks: Vec<String> = sections
        .iter()
        .take(MAX_SECTIONS)
        .map(|section| {
            let shown = section
                .lines
                .get(section.lines.len().saturating_sub(tail)..)
                .unwrap_or_default();
            let cut = if section.total > shown.len() {
                format!("last {} of {} lines", shown.len(), section.total)
            } else {
                format!("{} lines", shown.len())
            };
            let mut named = Vec::new();

            if !section.job.is_empty() {
                named.push(format!("job '{}'", section.job));
            }
            if !section.step.is_empty() && section.step != "UNKNOWN STEP" {
                named.push(format!("step '{}'", section.step));
            }
            let title = if named.is_empty() {
                "log".to_owned()
            } else {
                named.join(", ")
            };

            format!("== {title} ({cut})\n{}", shown.join("\n"))
        })
        .collect();

    if sections.len() > MAX_SECTIONS {
        blocks.push(format!(
            "({} more failing steps not shown)",
            sections.len().saturating_sub(MAX_SECTIONS)
        ));
    }

    blocks.join("\n\n")
}

/// What one `gh` run printed.
#[derive(Debug)]
pub struct GhOut {
    pub ok: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut text = String::new();

        if let Some(mut stream) = pipe {
            drop(stream.read_to_string(&mut text));
        }

        text
    })
}

/// `gh <args>` (in `dir`, when given) with both streams kept; one that cannot start or runs past the limit is a failure.
#[must_use]
pub fn gh_run(dir: Option<&Path>, args: &[&str]) -> GhOut {
    gh_run_within(dir, args, GH_LIMIT)
}

/// `gh_run` with its own limit, for a call that moves files.
#[must_use]
pub fn gh_run_within(dir: Option<&Path>, args: &[&str], limit: Duration) -> GhOut {
    let failed = |stderr: String| GhOut {
        ok: false,
        code: None,
        stdout: String::new(),
        stderr,
    };
    let mut command = Command::new("gh");

    command.args(args);
    if let Some(folder) = dir {
        command.current_dir(folder);
    }
    let spawned = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => return failed(error.to_string()),
    };
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = ob_spawn::wait_within(&mut child, limit);
    let (stdout, stderr) = (
        stdout.join().unwrap_or_default(),
        stderr.join().unwrap_or_default(),
    );

    status.map_or_else(
        || failed("gh timed out".to_owned()),
        |done| GhOut {
            ok: done.success(),
            code: done.code(),
            stdout,
            stderr,
        },
    )
}

/// Why a failed `gh` read failed: the last three lines of what it said.
fn reason_of(out: &GhOut) -> String {
    let text = if out.stderr.is_empty() {
        &out.stdout
    } else {
        &out.stderr
    };

    if text.trim().is_empty() {
        return "gh failed with no output".to_owned();
    }
    let lines: Vec<&str> = text.trim().lines().collect();

    lines
        .get(lines.len().saturating_sub(3)..)
        .unwrap_or_default()
        .join(" ")
}

/// The cache: one small JSON file per log under `dir`; every failure is a miss, and the newest `KEPT_FILES` are kept.
#[derive(Debug)]
pub struct LogStore {
    dir: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(rename = "v")]
    version: u64,
    sections: Vec<Section>,
}

impl LogStore {
    #[must_use]
    pub fn new(meta: &Path) -> Self {
        Self {
            dir: meta.join("ci-logs"),
        }
    }

    fn path_of(&self, key: &str) -> PathBuf {
        let safe: String = key
            .chars()
            .map(|part| {
                if part.is_ascii_alphanumeric() || matches!(part, '_' | '.' | '-') {
                    part
                } else {
                    '_'
                }
            })
            .collect();

        self.dir.join(format!("{safe}.json"))
    }

    fn read(&self, key: &str) -> Option<Vec<Section>> {
        let text = fs::read_to_string(self.path_of(key)).ok()?;
        let stored: Stored = serde_json::from_str(&text).ok()?;

        (stored.version == 1).then_some(stored.sections)
    }

    fn write(&self, key: &str, sections: &[Section]) {
        let Ok(body) = serde_json::to_string(&serde_json::json!({ "v": 1, "sections": sections }))
        else {
            return;
        };
        let target = self.path_of(key);
        let temp = target.with_extension(format!("{}.tmp", std::process::id()));

        // a cache that cannot write only costs the next read a fetch
        if fs::create_dir_all(&self.dir).is_err()
            || fs::write(&temp, format!("{body}\n")).is_err()
            || fs::rename(&temp, &target).is_err()
        {
            return;
        }
        self.prune();
    }

    fn prune(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut files: Vec<(SystemTime, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
            .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
            .collect();

        files.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        for (_, old) in files.into_iter().skip(KEPT_FILES) {
            drop(fs::remove_file(old));
        }
    }
}

/// Why a log could not be read, worded as `gh` worded it, and whether GitHub is rate limiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogError {
    pub reason: String,
    pub paused: bool,
}

impl LogError {
    fn plain(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            paused: false,
        }
    }

    /// A failed `gh` read: its reason, and a rate limit when what it said names one.
    fn of(out: &GhOut) -> Self {
        let said = if out.stderr.is_empty() {
            &out.stdout
        } else {
            &out.stderr
        };

        Self {
            reason: reason_of(out),
            paused: is_rate_limited(if said.is_empty() {
                "gh failed with no output"
            } else {
                said
            }),
        }
    }
}

/// A log read and how it was served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub sections: Vec<Section>,
    /// It came from the cache.
    pub cached: bool,
    /// The run is still going: nothing was stored.
    pub live: bool,
    pub conclusion: Option<String>,
}

/// A failed job's trimmed log (cached for good) or a run's (cached once complete); live and uncached while it runs.
///
/// # Errors
/// Why the log could not be read: what `gh` said, a rate limit among it.
pub(crate) fn fetch_logs(
    store: &LogStore,
    slug: &str,
    target: &LogTarget,
) -> Result<Vec<Section>, LogError> {
    fetch_detail(store, slug, target).map(|found| found.sections)
}

/// `fetch_logs` with how the log was served.
///
/// # Errors
/// Why the log could not be read: what `gh` said, a rate limit among it.
pub fn fetch_detail(store: &LogStore, slug: &str, target: &LogTarget) -> Result<Fetched, LogError> {
    fetch_gated(store, slug, target, &|| None)
}

fn pause_error(pause: &dyn Fn() -> Option<String>) -> Result<(), LogError> {
    pause().map_or(Ok(()), |reason| {
        Err(LogError {
            reason,
            paused: true,
        })
    })
}

/// [`fetch_detail`] behind a rate pause: `paused` says why GitHub may not be called (the server's gate), or none. A cached job log is
/// served while paused, a run is not (its attempt number comes from GitHub).
///
/// # Errors
/// The pause, or why the log could not be read.
pub fn fetch_gated(
    store: &LogStore,
    slug: &str,
    target: &LogTarget,
    pause: &dyn Fn() -> Option<String>,
) -> Result<Fetched, LogError> {
    fetch_through(store, slug, target, pause, &|args| gh_run(None, args))
}

/// [`fetch_gated`] over an injected `gh`: `gh` runs one command line and says what it printed.
///
/// # Errors
/// The pause, or why the log could not be read.
pub(crate) fn fetch_through(
    store: &LogStore,
    slug: &str,
    target: &LogTarget,
    pause: &dyn Fn() -> Option<String>,
    gh: &dyn Fn(&[&str]) -> GhOut,
) -> Result<Fetched, LogError> {
    let (key, complete, conclusion) = match target {
        LogTarget::Job(job) => {
            let key = format!("job-{job}");

            if let Some(hit) = store.read(&format!("{slug}/{key}")) {
                return Ok(Fetched {
                    sections: hit,
                    cached: true,
                    live: false,
                    conclusion: None,
                });
            }

            (key, true, None)
        }
        LogTarget::Run(run) => {
            // the attempt number is part of the key, and only GitHub knows it
            pause_error(pause)?;
            let meta = gh(&[
                "run",
                "view",
                run,
                "-R",
                slug,
                "--json",
                "status,conclusion,attempt",
            ]);

            if !meta.ok {
                return Err(LogError::of(&meta));
            }
            let Ok(parsed) = serde_json::from_str::<Value>(&meta.stdout) else {
                return Err(LogError::plain(
                    "gh run view printed something that is not JSON",
                ));
            };
            let complete = parsed.get("status").and_then(Value::as_str) == Some("completed");
            let attempt = parsed.get("attempt").and_then(Value::as_u64).unwrap_or(1);
            let key = format!("run-{run}-{attempt}");
            let conclusion = parsed
                .get("conclusion")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned);

            if complete && let Some(hit) = store.read(&format!("{slug}/{key}")) {
                return Ok(Fetched {
                    sections: hit,
                    cached: true,
                    live: false,
                    conclusion,
                });
            }

            (key, complete, conclusion)
        }
    };
    pause_error(pause)?;
    let read = match target {
        LogTarget::Job(job) => gh(&["run", "view", "--job", job, "-R", slug, "--log-failed"]),
        LogTarget::Run(run) => gh(&["run", "view", run, "-R", slug, "--log-failed"]),
    };

    if !read.ok {
        return Err(LogError::of(&read));
    }
    let sections = parse_failed_log(&read.stdout, KEPT_LINES);

    // an empty parse can be a log GitHub has not finished writing: read it again next time
    if complete && !sections.is_empty() {
        store.write(&format!("{slug}/{key}"), &sections);
    }

    Ok(Fetched {
        sections,
        cached: false,
        live: !complete,
        conclusion,
    })
}

/// What `ci logs` says to run to rerun the failure it printed.
#[derive(Debug, Clone, Copy, Default)]
pub struct Hint<'name> {
    /// The PR the failure belongs to.
    pub pr: Option<u64>,
    /// The run, when there is no PR.
    pub run: Option<&'name str>,
}

/// `render_sections` and the rerun hint: a `ci rerun` per failed job when the PR is known (`check_of` names the check of a job), else `gh run rerun`.
#[must_use]
pub fn render_hinted(
    sections: &[Section],
    tail: usize,
    hint: Hint<'_>,
    check_of: &dyn Fn(&str) -> String,
) -> String {
    let body = render_sections(sections, tail);
    let mut jobs: Vec<&str> = Vec::new();

    for section in sections {
        if !section.job.is_empty() && !jobs.contains(&section.job.as_str()) {
            jobs.push(&section.job);
        }
    }
    let text = match (hint.pr, hint.run) {
        (Some(pr), _) if !jobs.is_empty() => jobs
            .iter()
            .map(|job| {
                format!(
                    "overbridge ci rerun --pr {pr} --check {}",
                    serde_json::to_string(&check_of(job)).unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("\n       "),
        (_, Some(run)) => format!("gh run rerun {run} --failed"),
        _ => return body,
    };

    format!("{body}\n\nrerun (only if the log looks like infrastructure, not your change): {text}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn golden(file: &str) -> String {
        fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/golden")
                .join(file),
        )
        .unwrap_or_default()
    }

    fn sections_of(file: &str) -> Value {
        serde_json::from_str(&golden(file)).unwrap_or_default()
    }

    #[rstest]
    #[case(KEPT_LINES, "ci-logs-sections.json")]
    #[case(1, "ci-logs-keep.json")]
    fn a_failed_log_parses_as_typescript_parses_it(#[case] keep: usize, #[case] want: &str) {
        let parsed = parse_failed_log(&golden("ci-logs-raw.txt"), keep);

        assert_eq!(
            serde_json::to_value(&parsed).unwrap_or_default(),
            sections_of(want)
        );
    }

    #[rstest]
    #[case("ci-logs-raw.txt", 2, "ci-logs-render.txt")]
    #[case("ci-logs-many-raw.txt", 40, "ci-logs-many-render.txt")]
    fn sections_render_as_typescript_renders_them(
        #[case] raw: &str,
        #[case] tail: usize,
        #[case] want: &str,
    ) {
        let text = render_sections(&parse_failed_log(&golden(raw), KEPT_LINES), tail);

        assert_eq!(format!("{text}\n"), golden(want));
    }

    #[rstest]
    #[case("plain", Some("plain"))]
    #[case("\u{1b}[1;31mred\u{1b}[0m", Some("red"))]
    #[case("\u{1b}[broken", Some("roken"))]
    #[case("cut \u{1b}[12", Some("cut \u{1b}[12"))]
    #[case("2026-03-01T10:00:00.5Z with stamp", Some("with stamp"))]
    #[case("2026-03-01T10:00:00.5Zno space", Some("no space"))]
    #[case("2026-03-01 not a stamp", Some("2026-03-01 not a stamp"))]
    #[case("##[endgroup]", None)]
    #[case("##[remove-matcher]owner", None)]
    #[case("##[error]boom  ", Some("error: boom"))]
    #[case("a\rb\r", Some("ab"))]
    fn lines_are_cleaned(#[case] raw: &str, #[case] want: Option<&str>) {
        assert_eq!(clean_line(raw).as_deref(), want);
    }

    #[test]
    fn the_cache_keeps_a_finished_log_and_ignores_a_foreign_file() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let store = LogStore::new(dir.path());
        let sections = parse_failed_log(&golden("ci-logs-raw.txt"), KEPT_LINES);

        assert_eq!(store.read("o/r/job-1"), None);
        store.write("o/r/job-1", &sections);
        assert_eq!(store.read("o/r/job-1"), Some(sections));
        assert!(dir.path().join("ci-logs/o_r_job-1.json").exists());

        fs::write(
            dir.path().join("ci-logs/o_r_job-2.json"),
            r#"{"v":9,"sections":[]}"#,
        )
        .unwrap_or_default();
        assert_eq!(store.read("o/r/job-2"), None);
    }

    fn said(stdout: &str) -> GhOut {
        GhOut {
            ok: true,
            code: Some(0),
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }
    }

    fn refused(stderr: &str) -> GhOut {
        GhOut {
            ok: false,
            code: Some(1),
            stdout: String::new(),
            stderr: stderr.to_owned(),
        }
    }

    type Calls = std::rc::Rc<std::cell::RefCell<Vec<String>>>;

    /// Every command line `gh` was given, and `reply` as its answer.
    fn recorded(reply: impl Fn(&[&str]) -> GhOut) -> (impl Fn(&[&str]) -> GhOut, Calls) {
        let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = std::rc::Rc::clone(&calls);

        (
            move |args: &[&str]| {
                seen.borrow_mut().push(args.join(" "));
                reply(args)
            },
            calls,
        )
    }

    fn fetch(
        store: &LogStore,
        target: &LogTarget,
        gh: &dyn Fn(&[&str]) -> GhOut,
    ) -> Result<Fetched, LogError> {
        fetch_through(store, "o/r", target, &|| None, gh)
    }

    fn job(id: &str) -> LogTarget {
        LogTarget::Job(id.to_owned())
    }

    fn run_of(id: &str) -> LogTarget {
        LogTarget::Run(id.to_owned())
    }

    fn files_in(dir: &Path) -> usize {
        fs::read_dir(dir.join("ci-logs")).map_or(0, Iterator::count)
    }

    #[test]
    fn a_failed_job_is_read_once_then_served_from_the_cache() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let store = LogStore::new(dir.path());
        let (gh, calls) = recorded(|_| said(&golden("ci-logs-raw.txt")));
        let first = fetch(&store, &job("5"), &gh).unwrap_or_else(|error| panic!("{error:?}"));
        let second = fetch(&store, &job("5"), &gh).unwrap_or_else(|error| panic!("{error:?}"));

        assert_eq!((first.cached, second.cached), (false, true));
        assert_eq!(first.sections, second.sections);
        assert_eq!(
            *calls.borrow(),
            vec!["run view --job 5 -R o/r --log-failed".to_owned()]
        );
        assert_eq!(files_in(dir.path()), 1);
    }

    #[test]
    fn a_complete_run_is_cached_by_attempt_so_a_rerun_is_read_again() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let store = LogStore::new(dir.path());
        let attempt = std::cell::Cell::new(1);
        let (gh, calls) = recorded(|args| {
            if args.contains(&"--json") {
                said(&format!(
                    r#"{{"status":"completed","conclusion":"failure","attempt":{}}}"#,
                    attempt.get()
                ))
            } else {
                said(&golden("ci-logs-raw.txt"))
            }
        });
        let logs_read = || {
            calls
                .borrow()
                .iter()
                .filter(|call| call.ends_with("--log-failed"))
                .count()
        };

        fetch(&store, &run_of("9"), &gh).unwrap_or_else(|error| panic!("{error:?}"));
        let again = fetch(&store, &run_of("9"), &gh).unwrap_or_else(|error| panic!("{error:?}"));

        assert_eq!(
            (again.cached, again.conclusion.as_deref(), logs_read()),
            (true, Some("failure"), 1)
        );
        attempt.set(2);
        let rerun = fetch(&store, &run_of("9"), &gh).unwrap_or_else(|error| panic!("{error:?}"));

        assert_eq!((rerun.cached, logs_read()), (false, 2));
    }

    #[test]
    fn a_run_still_going_is_live_and_never_stored() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let store = LogStore::new(dir.path());
        let (gh, _) = recorded(|args| {
            if args.contains(&"--json") {
                said(r#"{"status":"in_progress","conclusion":"","attempt":1}"#)
            } else {
                said(&golden("ci-logs-raw.txt"))
            }
        });
        let found = fetch(&store, &run_of("9"), &gh).unwrap_or_else(|error| panic!("{error:?}"));

        assert_eq!((found.live, found.conclusion), (true, None));
        assert_eq!(files_in(dir.path()), 0);
    }

    #[test]
    fn an_empty_log_is_not_cached_so_it_is_read_again() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let store = LogStore::new(dir.path());
        let (gh, calls) = recorded(|_| said(""));

        fetch(&store, &job("5"), &gh).unwrap_or_else(|error| panic!("{error:?}"));
        fetch(&store, &job("5"), &gh).unwrap_or_else(|error| panic!("{error:?}"));

        assert_eq!(calls.borrow().len(), 2);
        assert_eq!(files_in(dir.path()), 0);
    }

    #[test]
    fn a_run_reply_that_is_not_json_is_a_failure() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let store = LogStore::new(dir.path());
        let (gh, _) = recorded(|_| said("nope"));

        assert_eq!(
            fetch(&store, &run_of("9"), &gh),
            Err(LogError {
                reason: "gh run view printed something that is not JSON".to_owned(),
                paused: false,
            })
        );
    }

    #[test]
    fn a_pause_makes_no_gh_call_but_the_cache_still_answers() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let store = LogStore::new(dir.path());
        let (gh, calls) = recorded(|_| said(&golden("ci-logs-raw.txt")));
        let paused = || Some("paused until 12:00".to_owned());
        let pause = |target: &LogTarget| fetch_through(&store, "o/r", target, &paused, &gh);

        fetch(&store, &job("5"), &gh).unwrap_or_else(|error| panic!("{error:?}"));

        assert_eq!(pause(&job("5")).map(|found| found.cached), Ok(true));
        let blocked = Err(LogError {
            reason: "paused until 12:00".to_owned(),
            paused: true,
        });

        assert_eq!(pause(&job("6")), blocked);
        assert_eq!(pause(&run_of("6")), blocked);
        assert_eq!(calls.borrow().len(), 1);
    }

    #[rstest]
    #[case("API rate limit exceeded for user", true)]
    #[case("log not found", false)]
    fn a_failure_is_a_pause_only_when_github_is_limiting(
        #[case] said_by_gh: &str,
        #[case] paused: bool,
    ) {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let store = LogStore::new(dir.path());
        let (gh, _) = recorded(|_| refused(said_by_gh));

        assert_eq!(
            fetch(&store, &job("5"), &gh),
            Err(LogError {
                reason: said_by_gh.to_owned(),
                paused,
            })
        );
        assert_eq!(files_in(dir.path()), 0);
    }
}
