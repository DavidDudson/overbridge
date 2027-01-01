//! What `nx` prints: its task blocks, and the commands that rerun the failed ones.

use std::sync::LazyLock;

use ob_check::changed::summary::{Cache, Outcome, Pattern, Row, TaskRun, group};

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
            let note_hit = group(&found, line, 3)
                .is_some_and(|note| note.to_ascii_lowercase().contains("cache"));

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
    fn finish(mut self) -> TaskRun {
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

        TaskRun {
            rows: self.rows.into_iter().map(|(_, row)| row).collect(),
            blocks: self.blocks,
        }
    }
}

/// The tasks of an Nx static-output run: each `> nx run project:target [cache note]` header, the lines under it, and the "Failed tasks" list at the end.
#[must_use]
pub fn parse_nx_run(output: &str) -> TaskRun {
    let plain = ob_termtext::strip_ansi(output);
    let mut scan = Scan::default();

    for line in plain.split('\n') {
        scan.line(line);
    }

    scan.finish()
}

/// `nx run-many` argument lists that rerun only the failed targets: one command per target, over its failed projects.
#[must_use]
pub fn nx_rerun(rows: &[Row]) -> Vec<String> {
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
