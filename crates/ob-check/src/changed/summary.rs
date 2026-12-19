//! The one summary `overbridge check --changed` prints: a table of every target that ran, the failures grouped by file, and the
//! command that reruns only what failed. The port of `src/check-summary.ts`; the goldens in `tests/changed/cases.json` were recorded from it.

use std::cmp::Ordering;
use std::sync::LazyLock;

use regress::Regex;

/// How a target ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Pass,
    Fail,
    Killed,
    Timeout,
    Queued,
}

impl Outcome {
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Killed => "killed",
            Self::Timeout => "timeout",
            Self::Queued => "queued",
        }
    }

    const fn failed(self) -> bool {
        !matches!(self, Self::Pass | Self::Queued)
    }
}

/// Whether Nx took a task from its cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cache {
    Hit,
    Miss,
}

/// One target's result. A row with no `cache` shows "-" in that column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) project: String,
    pub(crate) target: String,
    pub(crate) outcome: Outcome,
    pub(crate) cache: Option<Cache>,
    pub(crate) duration_ms: Option<i64>,
    pub(crate) queue_wait_ms: Option<i64>,
}

impl Row {
    pub(crate) fn new(project: &str, target: &str, outcome: Outcome) -> Self {
        Self {
            project: project.to_owned(),
            target: target.to_owned(),
            outcome,
            cache: None,
            duration_ms: None,
            queue_wait_ms: None,
        }
    }
}

/// The first lines reported against a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) file: String,
    pub(crate) lines: Vec<String>,
}

/// What the summary is built from.
#[derive(Debug, Clone)]
pub(crate) struct SummaryInput<'run> {
    pub(crate) repo: &'run str,
    pub(crate) rows: &'run [Row],
    pub(crate) failures: &'run [Failure],
    /// Commands that rerun only what failed.
    pub(crate) rerun: &'run [String],
    /// Wall time of the whole run, when known.
    pub(crate) total_ms: Option<i64>,
}

/// The text to print and the exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) text: String,
    /// 0 when every row passed; 124 when one timed out, else 137 when one was killed; else 1; 75 when only queued rows are left.
    pub(crate) exit_code: i32,
}

const QUEUED_EXIT: i32 = 75;
/// Lines of a file's failure the summary keeps.
const FAILURE_LINES: usize = 3;
/// Files whose failures are listed before "and n more".
const FAILURE_FILES: usize = 15;

/// JavaScript's `String.prototype.trim` set.
const fn is_js_space(ch: char) -> bool {
    (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}'
}

pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

/// `Number#toFixed(1)`: an exact tie goes up, as JavaScript rounds it.
fn one_decimal(value: f64) -> String {
    let quarters = value * 4.0;
    let tie = quarters.fract().abs() < f64::EPSILON && (quarters.abs() % 2.0) > 0.5;

    if tie {
        format!("{:.1}", ((value * 10.0).floor() + 1.0) / 10.0)
    } else {
        format!("{value:.1}")
    }
}

/// `formatMs`: milliseconds under a second, seconds under a minute, else minutes and seconds.
pub(crate) fn format_ms(ms: Option<i64>) -> String {
    let Some(ms) = ms else {
        return "-".to_owned();
    };

    if ms < 1000 {
        return format!("{ms}ms");
    }
    if ms < 60_000 {
        let seconds = i32::try_from(ms).map_or(0.0, f64::from) / 1000.0;

        return format!("{}s", one_decimal(seconds));
    }
    let minutes = ms.div_euclid(60_000);
    let seconds = ms.rem_euclid(60_000).saturating_add(500) / 1000;

    format!("{minutes}m{seconds:02}s")
}

/// The width `String#length` gives.
fn width(text: &str) -> usize {
    text.encode_utf16().count()
}

/// A left-aligned table, columns separated by two spaces.
fn table(head: &[&str], body: &[Vec<String>]) -> Vec<String> {
    let widths: Vec<usize> = head
        .iter()
        .enumerate()
        .map(|(at, name)| {
            body.iter()
                .map(|row| row.get(at).map_or(0, |cell| width(cell)))
                .fold(width(name), usize::max)
        })
        .collect();
    let line = |cells: Vec<&str>| {
        let padded: Vec<String> = cells
            .iter()
            .enumerate()
            .map(|(at, cell)| {
                let want = widths.get(at).copied().unwrap_or(0);

                format!("{cell}{}", " ".repeat(want.saturating_sub(width(cell))))
            })
            .collect();

        padded.join("  ").trim_end_matches(is_js_space).to_owned()
    };
    let mut out = vec![line(head.to_vec())];

    out.extend(
        body.iter()
            .map(|row| line(row.iter().map(String::as_str).collect())),
    );

    out
}

/// The primary weight of one character under the root collation, for the characters a project name holds.
fn weight(ch: char) -> (u8, u32) {
    const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

    if ch == ' ' {
        return (0, 0);
    }
    if let Some(at) = PUNCTUATION.find(ch) {
        return (1, u32::try_from(at).unwrap_or(0));
    }
    if ch.is_ascii_digit() {
        return (2, u32::from(ch));
    }

    (3, ch.to_lowercase().next().map_or(0, u32::from))
}

/// `localeCompare` for the names of projects and targets: letters ignore case first, then lower case sorts before upper.
pub(crate) fn locale_cmp(left: &str, right: &str) -> Ordering {
    let primary = |text: &str| text.chars().map(weight).collect::<Vec<_>>();

    primary(left).cmp(&primary(right)).then_with(|| {
        left.chars()
            .zip(right.chars())
            .find(|(one, other)| one != other)
            .map_or(Ordering::Equal, |(one, _)| {
                if one.is_lowercase() {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            })
    })
}

/// The table of every row, failed ones first.
fn rows_table(rows: &[&Row]) -> Vec<String> {
    let body: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            let cache = match row.cache {
                Some(Cache::Hit) => "hit",
                Some(Cache::Miss) => "miss",
                None => "-",
            };

            vec![
                format!("{}:{}", row.project, row.target),
                row.outcome.word().to_owned(),
                cache.to_owned(),
                format_ms(row.duration_ms),
                format_ms(row.queue_wait_ms),
            ]
        })
        .collect();

    table(&["target", "result", "cache", "time", "queued"], &body)
}

/// The count line under the table.
fn count_line(rows: &[&Row], total_ms: Option<i64>) -> String {
    let bad = rows.iter().filter(|row| row.outcome.failed()).count();
    let waiting = rows
        .iter()
        .filter(|row| row.outcome == Outcome::Queued)
        .count();
    let hits = rows
        .iter()
        .filter(|row| row.cache == Some(Cache::Hit))
        .count();
    let cache = if rows.iter().any(|row| row.cache.is_some()) {
        format!(", {hits} from cache")
    } else {
        String::new()
    };
    let total = total_ms.map_or_else(String::new, |ms| format!(" in {}", format_ms(Some(ms))));
    let later = if waiting > 0 {
        format!(
            ", {waiting} queued: their results are typed into this session when they end, so end your turn now"
        )
    } else {
        String::new()
    };
    let did_not = if bad == 0 {
        String::new()
    } else {
        format!(", {bad} did not")
    };

    format!(
        "{}/{} passed{cache}{total}{did_not}{later}",
        rows.len().saturating_sub(bad).saturating_sub(waiting),
        rows.len()
    )
}

/// The failures section: files with their first lines, up to the cap.
fn failure_lines(failures: &[Failure]) -> Vec<String> {
    let mut out = vec![String::new(), "failures by file:".to_owned()];

    for failure in failures.iter().take(FAILURE_FILES) {
        out.push(format!("  {}", failure.file));
        out.extend(
            failure
                .lines
                .iter()
                .take(FAILURE_LINES)
                .map(|line| format!("    {}", js_trim(line))),
        );
    }
    if failures.len() > FAILURE_FILES {
        out.push(format!(
            "  ... and {} more files",
            failures.len().saturating_sub(FAILURE_FILES)
        ));
    }

    out
}

/// 0 when every row passed (75 when only queued ones are left); 124 when one timed out, else 137 when one was killed; else 1.
fn exit_of(rows: &[&Row]) -> i32 {
    let any = |outcome: Outcome| rows.iter().any(|row| row.outcome == outcome);

    if rows.iter().any(|row| row.outcome.failed()) {
        if any(Outcome::Timeout) {
            124
        } else if any(Outcome::Killed) {
            137
        } else {
            1
        }
    } else if any(Outcome::Queued) {
        QUEUED_EXIT
    } else {
        0
    }
}

/// The summary text and exit code. Every row is listed, failed ones first.
pub(crate) fn build_summary(input: &SummaryInput<'_>) -> Summary {
    let mut rows: Vec<&Row> = input.rows.iter().collect();

    rows.sort_by(|left, right| {
        right
            .outcome
            .failed()
            .cmp(&left.outcome.failed())
            .then_with(|| locale_cmp(&left.project, &right.project))
            .then_with(|| locale_cmp(&left.target, &right.target))
    });
    let mut out = rows_table(&rows);

    out.push(String::new());
    out.push(count_line(&rows, input.total_ms));
    if !input.failures.is_empty() {
        out.extend(failure_lines(input.failures));
    }
    if rows.iter().any(|row| row.outcome.failed()) && !input.rerun.is_empty() {
        out.push(String::new());
        out.push("rerun only what failed:".to_owned());
        out.extend(
            input
                .rerun
                .iter()
                .map(|command| format!("  overbridge check {} -- {command}", input.repo)),
        );
    }

    Summary {
        text: out.join("\n"),
        exit_code: exit_of(&rows),
    }
}

/// The outcome of a run's exit code: 124 is the check queue's time limit, 137 its stall kill.
pub(crate) const fn outcome_of_exit(code: i32) -> Outcome {
    match code {
        0 => Outcome::Pass,
        124 => Outcome::Timeout,
        137 => Outcome::Killed,
        _ => Outcome::Fail,
    }
}

/// What `parse_nx_run` reads from the output of `nx run-many --output-style=static`.
#[derive(Debug, Clone, Default)]
pub(crate) struct NxRun {
    pub(crate) rows: Vec<Row>,
    /// Each task's output lines, by `project:target`.
    pub(crate) blocks: Vec<(String, Vec<String>)>,
}

impl NxRun {
    fn block(&self, key: &str) -> &[String] {
        self.blocks
            .iter()
            .find(|(name, _)| name == key)
            .map_or(&[], |(_, lines)| lines.as_slice())
    }
}

/// A fixed pattern. One that does not compile never matches; the goldens fail on it.
struct Pattern(Option<Regex>);

impl Pattern {
    fn new(source: &str, flags: &str) -> Self {
        Self(Regex::with_flags(source, flags).ok())
    }

    fn find(&self, text: &str) -> Option<regress::Match> {
        self.0.as_ref().and_then(|regex| regex.find(text))
    }
}

static HEADER: LazyLock<Pattern> = LazyLock::new(|| {
    Pattern::new(
        r"^> nx run ([^\s:]+):([^\s:]+)(?::\S+)?(?:\s+\[(.*)\])?\s*$",
        "",
    )
});
static FAILED_TASK: LazyLock<Pattern> =
    LazyLock::new(|| Pattern::new(r"^\s*-\s+([^\s:]+):([^\s:]+)\s*$", ""));
static FAILED_HEAD: LazyLock<Pattern> =
    LazyLock::new(|| Pattern::new(r"^\s*Failed tasks:?\s*$", ""));
static CACHE_WORD: LazyLock<Pattern> = LazyLock::new(|| Pattern::new("cache", "i"));
static FILE_REF: LazyLock<Pattern> = LazyLock::new(|| {
    Pattern::new(
        r"([\w@./-]+\.(?:tsx?|jsx?|mjs|cjs|html|scss|css|json|rs|go|py|vue|svelte)):(\d+)",
        "",
    )
});
static FILE_HEAD: LazyLock<Pattern> = LazyLock::new(|| {
    Pattern::new(
        r"^\s*(?:FAIL\s+)?(?:/|\./)?([\w@./-]+\.(?:tsx?|jsx?|mjs|cjs|html|scss|css|json|rs|go|py|vue|svelte))\s*$",
        "",
    )
});

fn group<'text>(found: &regress::Match, text: &'text str, at: usize) -> Option<&'text str> {
    found.group(at).and_then(|span| text.get(span))
}

/// The state of one pass over an Nx run's output.
#[derive(Default)]
struct Scan {
    blocks: Vec<(String, Vec<String>)>,
    rows: Vec<(String, Row)>,
    failed_tasks: Vec<String>,
    current: Option<String>,
    in_failed: bool,
}

impl Scan {
    /// A `> nx run project:target [note]` line starts that task's block and row.
    fn header(&mut self, project: &str, target: &str, hit: bool) {
        let key = format!("{project}:{target}");
        let mut row = Row::new(project, target, Outcome::Pass);

        row.cache = Some(if hit { Cache::Hit } else { Cache::Miss });
        match self.blocks.iter_mut().find(|(name, _)| *name == key) {
            Some((_, lines)) => lines.clear(),
            None => self.blocks.push((key.clone(), Vec::new())),
        }
        match self.rows.iter_mut().find(|(name, _)| *name == key) {
            Some((_, slot)) => *slot = row,
            None => self.rows.push((key.clone(), row)),
        }
        self.current = Some(key);
        self.in_failed = false;
    }

    fn failed_task(&mut self, line: &str) {
        let Some(found) = FAILED_TASK.find(line) else {
            return;
        };
        let key = format!(
            "{}:{}",
            group(&found, line, 1).unwrap_or_default(),
            group(&found, line, 2).unwrap_or_default()
        );

        if !self.failed_tasks.contains(&key) {
            self.failed_tasks.push(key);
        }
    }

    fn line(&mut self, line: &str) {
        if let Some(found) = HEADER.find(line) {
            let note_hit =
                group(&found, line, 3).is_some_and(|note| CACHE_WORD.find(note).is_some());

            self.header(
                group(&found, line, 1).unwrap_or_default(),
                group(&found, line, 2).unwrap_or_default(),
                note_hit,
            );
        } else if FAILED_HEAD.find(line).is_some() {
            self.in_failed = true;
            self.current = None;
        } else if self.in_failed {
            self.failed_task(line);
        } else if let Some(key) = &self.current
            && let Some((_, lines)) = self.blocks.iter_mut().find(|(name, _)| name == key)
        {
            lines.push(line.to_owned());
        }
    }

    /// The failed tasks the list names become failed rows, added when the output never showed their header.
    fn finish(mut self) -> NxRun {
        for key in &self.failed_tasks {
            if let Some((_, row)) = self.rows.iter_mut().find(|(name, _)| name == key) {
                row.outcome = Outcome::Fail;
                continue;
            }
            let mut parts = key.split(':');
            let project = parts.next().unwrap_or_default();
            let target = parts.next().unwrap_or_default();

            self.rows
                .push((key.clone(), Row::new(project, target, Outcome::Fail)));
        }

        NxRun {
            rows: self.rows.into_iter().map(|(_, row)| row).collect(),
            blocks: self.blocks,
        }
    }
}

/// The tasks of an Nx static-output run: each `> nx run project:target [cache note]` header, the lines under it, and the "Failed tasks" list at the end.
pub(crate) fn parse_nx_run(output: &str) -> NxRun {
    let plain = super::ansi::strip_ansi(output);
    let mut scan = Scan::default();

    for line in plain.split('\n') {
        scan.line(line);
    }

    scan.finish()
}

/// `groups.set(file, groups.get(file) ?? [])` of an insertion-ordered map.
fn touch(groups: &mut Vec<(String, Vec<String>)>, file: &str) {
    if !groups.iter().any(|(name, _)| name == file) {
        groups.push((file.to_owned(), Vec::new()));
    }
}

fn add_line(groups: &mut Vec<(String, Vec<String>)>, file: &str, line: &str) {
    touch(groups, file);
    if let Some((_, list)) = groups.iter_mut().find(|(name, _)| name == file)
        && list.len() < FAILURE_LINES
        && !js_trim(line).is_empty()
    {
        list.push(line.to_owned());
    }
}

/// Sort one task's lines into `groups`; the last file the lines named, if any.
fn group_lines(
    key: &str,
    lines: &[String],
    groups: &mut Vec<(String, Vec<String>)>,
) -> Option<String> {
    let mut file: Option<String> = None;

    for line in lines {
        if let Some(found) = FILE_REF.find(line) {
            let named = group(&found, line, 1).unwrap_or(key).to_owned();

            add_line(groups, &named, line);
            file = Some(named);
        } else if let Some(found) = FILE_HEAD.find(line) {
            let named = group(&found, line, 1).unwrap_or(key).to_owned();

            touch(groups, &named);
            file = Some(named);
        } else if let Some(named) = &file
            && !js_trim(line).is_empty()
        {
            add_line(groups, named, line);
        }
    }

    file
}

/// Failed tasks' output grouped by file: a `path:line` reference starts or extends that file's group, a bare path line starts one that the lines below belong to. Output with no file reference lands under the task name.
pub(crate) fn failures_by_file(run: &NxRun) -> Vec<Failure> {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();

    for row in run.rows.iter().filter(|row| row.outcome != Outcome::Pass) {
        let key = format!("{}:{}", row.project, row.target);
        let lines = run.block(&key);

        if group_lines(&key, lines, &mut groups).is_none() {
            let kept: Vec<&String> = lines
                .iter()
                .filter(|line| !js_trim(line).is_empty())
                .collect();

            for line in kept.iter().skip(kept.len().saturating_sub(FAILURE_LINES)) {
                add_line(&mut groups, &key, line);
            }
        }
    }

    groups
        .into_iter()
        .map(|(file, lines)| Failure { file, lines })
        .collect()
}

/// `nx run-many` argument lists that rerun only the failed targets: one command per target, over its failed projects.
pub(crate) fn nx_rerun(rows: &[Row]) -> Vec<String> {
    let mut by_target: Vec<(&str, Vec<&str>)> = Vec::new();

    for row in rows.iter().filter(|row| row.outcome != Outcome::Pass) {
        match by_target
            .iter_mut()
            .find(|(target, _)| *target == row.target)
        {
            Some((_, projects)) => projects.push(&row.project),
            None => by_target.push((&row.target, vec![&row.project])),
        }
    }

    by_target
        .into_iter()
        .map(|(target, mut projects)| {
            projects.sort_unstable();
            projects.dedup();

            format!(
                "nx run-many -t {target} -p {} --output-style=static",
                projects.join(",")
            )
        })
        .collect()
}
