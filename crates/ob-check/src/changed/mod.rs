//! `overbridge check <repo> --changed`: work out what the branch changed, run the repo's lint,
//! typecheck and test targets for it, run every one to the end even after a failure, and print one summary.
//!
//! A [`Planner`] plans a repo's targets with its build tool; a repo with none runs each configured command as its own
//! check. The goldens in `tests/changed/cases.json` are frozen.

#![expect(
    clippy::module_name_repetitions,
    reason = "the providers read these names apart from their modules"
)]

pub mod lint;
mod planner;
pub mod summary;

pub use planner::{Lookup, Planner, Profile, Split, SplitWords, TargetsOf};

use ob_shellview::Vocabulary;
use std::collections::BTreeMap;

use ob_shellview::{shell_quote, split_command};
use serde_json::Value;

use summary::{
    Failure, Outcome, RERUN_CHANGED, Row, Summary, SummaryInput, TaskRun, build_summary,
    failures_by_file, js_trim, outcome_of_exit,
};

/// The targets a run covers when `--targets` is not given.
pub(crate) const DEFAULT_TARGETS: [&str; 3] = ["lint", "typecheck", "test"];

/// Where a run's changes come from and what it runs.
#[derive(Debug, Clone)]
pub struct ChangedPlan {
    /// The tool names that read the planned commands.
    pub vocabulary: Vocabulary,
    pub repo: String,
    /// The ref the changes are measured against.
    pub base: String,
    /// Targets to run, in order.
    pub targets: Vec<String>,
    /// The build tool that plans this repo; `None` runs the configured commands.
    pub planner: Option<Planner>,
    /// The repo's `commands` by name.
    pub commands: BTreeMap<String, String>,
    /// The planner's targets and their command templates.
    pub templates: BTreeMap<String, String>,
    /// The repo's `check-changed` block, which the planner reads its own settings from.
    pub settings: Value,
    /// Files changed since the merge base with `base`; `None` when nothing needs them or git could not say.
    pub changed: Option<Vec<String>>,
    /// `check-scope.full-suite-recipes` under `enforce`: a target whose full command runs one is narrowed instead.
    pub full_suite: Vec<String>,
    pub per_package: bool,
    /// `check-scope.lint: changed`: how the `lint` target runs; `None` runs it like any other target.
    pub lint: Option<ChangedLint>,
}

/// The changed-files lint of one run.
#[derive(Debug, Clone)]
pub struct ChangedLint {
    /// The written [`lint::SCRIPT`].
    pub script: String,
    /// The worktree's path.
    pub root: String,
    /// The groups and the source files under no config; `None` when git could not list the changes.
    pub groups: Option<(Vec<lint::LintGroup>, Vec<String>)>,
}

/// One queued check with its output captured.
#[derive(Debug, Clone, Default)]
pub struct StepResult {
    pub code: i32,
    pub output: String,
    pub wall_ms: i64,
    /// Time spent waiting in the check queue, when the history says.
    pub queued_ms: Option<i64>,
    pub queued: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    List,
    Target,
    /// A target run over everything because the change reaches it all, so only `--changed` can rerun it.
    FullTarget,
}

pub trait Deps {
    /// Run one command as its own check, its output captured.
    ///
    /// # Errors
    fn step(&self, cmd: &[String], kind: StepKind) -> StepResult;
    fn log(&self, line: &str);
    fn tree(&self) -> Option<String> {
        None
    }
}

pub fn say(deps: &dyn Deps, line: &str) {
    deps.log(&format!("overbridge check --changed: {line}"));
}

/// The last non-blank lines of `output`.
#[must_use]
pub fn tail(output: &str) -> Vec<String> {
    let kept: Vec<&str> = output
        .split('\n')
        .filter(|line| !js_trim(line).is_empty())
        .collect();

    kept.iter()
        .skip(kept.len().saturating_sub(3))
        .map(|line| (*line).to_owned())
        .collect()
}

#[must_use]
pub const fn exit_only(exit_code: i32) -> Summary {
    Summary {
        text: String::new(),
        exit_code,
    }
}

#[must_use]
pub const fn outcome_of(result: &StepResult) -> Outcome {
    if result.queued {
        Outcome::Queued
    } else {
        outcome_of_exit(result.code)
    }
}

#[must_use]
pub fn timed_row(project: &str, target: &str, outcome: Outcome, result: &StepResult) -> Row {
    let mut row = Row::new(project, target, outcome);

    row.duration_ms = Some(result.wall_ms);
    row.queue_wait_ms = result.queued_ms;

    row
}

/// The failure lines of one step: the output grouped by file.
pub fn step_failures(project: &str, target: &str, outcome: Outcome, output: &str) -> Vec<Failure> {
    failures_by_file(&TaskRun {
        rows: vec![Row::new(project, target, outcome)],
        blocks: vec![(
            format!("{project}:{target}"),
            output.split('\n').map(str::to_owned).collect(),
        )],
    })
}

/// One command a `--changed` run queues, and the row it reports as.
#[derive(Debug, Clone)]
pub struct Step {
    pub project: String,
    pub target: String,
    pub command: String,
    pub kind: StepKind,
}

impl Step {
    /// The repo's own command for `target`.
    #[must_use]
    pub fn whole(plan: &ChangedPlan, target: &str, command: String, kind: StepKind) -> Self {
        Self {
            project: plan.repo.clone(),
            target: target.to_owned(),
            command,
            kind,
        }
    }

    /// One package's part of a split command.
    #[must_use]
    pub fn part(target: &str, part: Split, kind: StepKind) -> Self {
        Self {
            project: part.label,
            target: target.to_owned(),
            command: shell_join(&part.words),
            kind,
        }
    }
}

#[must_use]
pub fn shell_join(words: &[String]) -> String {
    words
        .iter()
        .map(|word| {
            if words_of(word).is_some_and(|found| found == [word.as_str()]) {
                word.clone()
            } else {
                shell_quote(word)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The words of `command` when it is one simple command.
#[must_use]
pub fn words_of(command: &str) -> Option<Vec<String>> {
    match split_command(command) {
        Ok(mut segments) if segments.len() == 1 => segments.pop(),
        Ok(_) | Err(_) => None,
    }
}

const SIGNALLED: [i32; 3] = [129, 130, 143];

struct Ran {
    summary: Summary,
    failed: Option<i32>,
}

fn run_steps(repo: &str, base: &str, steps: &[Step], deps: &dyn Deps) -> Ran {
    let mut rows: Vec<Row> = Vec::new();
    let mut failures: Vec<Failure> = Vec::new();
    let mut rerun: Vec<String> = Vec::new();
    let mut total = 0_i64;
    let mut failed = None;
    let before = deps.tree();

    for Step {
        project,
        target,
        command,
        kind,
    } in steps
    {
        let Some(words) = words_of(command) else {
            rows.push(Row::new(project, target, Outcome::Fail));
            failures.push(Failure {
                file: format!("commands.{target}"),
                lines: vec!["not one simple command, so overbridge check cannot run it".to_owned()],
            });
            continue;
        };
        let result = deps.step(&words, *kind);
        let outcome = outcome_of(&result);

        total = total.saturating_add(result.wall_ms);
        rows.push(timed_row(project, target, outcome, &result));
        if !matches!(outcome, Outcome::Pass | Outcome::Queued) {
            // a full run is only let through from `--changed` itself
            rerun.push(match kind {
                StepKind::FullTarget => {
                    format!("{RERUN_CHANGED} --base {base} --targets {target}")
                }
                StepKind::List | StepKind::Target => command.clone(),
            });
            failures.extend(step_failures(project, target, outcome, &result.output));
            failed.get_or_insert(result.code);
        }
        if SIGNALLED.contains(&result.code) {
            failed = Some(result.code);
            break;
        }
    }
    if before != deps.tree() {
        deps.log("overbridge check: the worktree changed while these checks ran, so their results come from different trees");
    }

    Ran {
        summary: build_summary(&SummaryInput {
            repo,
            rows: &rows,
            failures: &failures,
            rerun: &rerun,
            total_ms: Some(total),
        }),
        failed,
    }
}

pub(crate) fn check_split(repo: &str, parts: Vec<Split>, deps: &dyn Deps) -> i32 {
    let steps: Vec<Step> = parts
        .into_iter()
        .map(|part| {
            let target = part.words.get(1).cloned().unwrap_or_default();

            Step::part(&target, part, StepKind::Target)
        })
        .collect();

    deps.log(&format!(
        "overbridge check: {} checks, one per package, run one at a time",
        steps.len()
    ));
    let Ran { summary, failed } = run_steps(repo, "", &steps, deps);

    if !summary.text.is_empty() {
        deps.log(&summary.text);
    }

    failed.unwrap_or(summary.exit_code)
}

/// The configured command of `target`, as one step; says why there is none.
pub fn configured_step(plan: &ChangedPlan, target: &str, deps: &dyn Deps) -> Option<Step> {
    let found = plan.commands.get(target).filter(|text| !text.is_empty());

    if found.is_none() {
        say(
            deps,
            &format!("{} has no `commands.{target}`. Skipped it", plan.repo),
        );
    }

    found.map(|command| Step::whole(plan, target, command.clone(), StepKind::Target))
}

/// Run the planned steps to the end and summarise them; `skipped` says a target was left out on purpose.
pub fn run_planned(
    plan: &ChangedPlan,
    planned: &[Step],
    skipped: bool,
    deps: &dyn Deps,
) -> Summary {
    if planned.is_empty() && skipped {
        return exit_only(0);
    }
    if planned.is_empty() {
        say(
            deps,
            &format!(
                "{} has none of {} under `commands` in overbridge.yml. Nothing ran",
                plan.repo,
                plan.targets.join(", ")
            ),
        );

        return exit_only(1);
    }

    run_steps(&plan.repo, &plan.base, planned, deps).summary
}

fn commands_changed(plan: &ChangedPlan, deps: &dyn Deps) -> Summary {
    let planned: Vec<Step> = plan
        .targets
        .iter()
        .filter_map(|target| configured_step(plan, target, deps))
        .collect();

    run_planned(plan, &planned, false, deps)
}

const LINT_TARGET: &str = "lint";

/// One step per `ESLint` config the changed files sit under.
fn lint_changed(plan: &ChangedPlan, lint: &ChangedLint, deps: &dyn Deps) -> i32 {
    let Some((groups, orphans)) = &lint.groups else {
        say(
            deps,
            &format!(
                "git could not list the changes since {}. Lint did not run",
                plan.base
            ),
        );

        return 1;
    };

    if !orphans.is_empty() {
        say(
            deps,
            &format!(
                "not linted, under no flat ESLint config (eslint.config.*, ESLint 9 or later): {}. Set check-scope.lint: project for a repo without one",
                orphans.join(", ")
            ),
        );
    }
    let others = match plan
        .planner
        .map(|planner| (planner.other_linters)(plan, deps))
        .transpose()
    {
        Ok(others) => others.unwrap_or_default(),
        Err(code) => return code,
    };

    if groups.is_empty() && others.is_empty() {
        if !orphans.is_empty() {
            return 1;
        }
        say(
            deps,
            &format!(
                "no file changed since {} is under an ESLint config. Skipped `{LINT_TARGET}`",
                plan.base
            ),
        );

        return 0;
    }
    let steps: Vec<Step> = groups
        .iter()
        .map(|group| {
            // absolute, as the step runs in the caller's folder
            let folder = match group.dir.as_str() {
                "." => lint.root.clone(),
                dir => format!("{}/{dir}", lint.root),
            };
            let words: Vec<String> = ["node", &lint.script, &folder]
                .into_iter()
                .map(str::to_owned)
                .chain(group.files.iter().cloned())
                .collect();

            Step {
                project: group.dir.clone(),
                target: LINT_TARGET.to_owned(),
                command: shell_join(&words),
                // the rerun is `--changed` again, not the long node command
                kind: StepKind::FullTarget,
            }
        })
        .chain(others)
        .collect();
    let ran = run_steps(&plan.repo, &plan.base, &steps, deps);

    if !ran.summary.text.is_empty() {
        deps.log(&ran.summary.text);
    }

    match ran.failed.filter(|code| SIGNALLED.contains(code)) {
        Some(signal) => signal,
        None => worst(i32::from(!orphans.is_empty()), ran.summary.exit_code),
    }
}

/// A time limit beats a stall, then any failure, a queued run and a pass, as in one summary.
fn worst(first: i32, second: i32) -> i32 {
    let rank = |code: &i32| match code {
        124 => 4,
        137 => 3,
        0 => 0,
        75 => 1,
        _ => 2,
    };

    [second, first]
        .into_iter()
        .max_by_key(rank)
        .unwrap_or(first)
}

/// Run everything the branch changed and print the summary. Returns the exit code: non-zero when anything failed or could not run.
pub fn check_changed(plan: &ChangedPlan, deps: &dyn Deps) -> i32 {
    let Some(lint) = plan
        .lint
        .as_ref()
        .filter(|_| plan.targets.iter().any(|target| target == LINT_TARGET))
    else {
        return check_targets(plan, deps);
    };
    let linted = lint_changed(plan, lint, deps);

    if SIGNALLED.contains(&linted) {
        return linted;
    }
    let rest = ChangedPlan {
        targets: plan
            .targets
            .iter()
            // a planner's own lint covers other files than ESLint does
            .filter(|target| *target != LINT_TARGET || plan.templates.contains_key(LINT_TARGET))
            .cloned()
            .collect(),
        ..plan.clone()
    };

    let configured =
        |target: &String| plan.commands.contains_key(target) || plan.templates.contains_key(target);
    let lists_projects = plan.planner.is_some_and(|planner| planner.lists_projects);

    if rest.targets.is_empty() || (!lists_projects && !rest.targets.iter().any(configured)) {
        return linted;
    }

    worst(linted, check_targets(&rest, deps))
}

fn check_targets(plan: &ChangedPlan, deps: &dyn Deps) -> i32 {
    let result = plan.planner.map_or_else(
        || commands_changed(plan, deps),
        |planner| (planner.changed)(plan, deps),
    );

    if !result.text.is_empty() {
        deps.log(&result.text);
    }

    result.exit_code
}
