//! `overbridge check <repo> --changed`: work out what the branch changed, run the repo's lint,
//! typecheck and test targets for it, run every one to the end even after a failure, and print one summary.
//!
//! A repo with Nx gets one check per changed project and target (or, with
//! `check-changed.split: false`, one `nx run-many`); any other repo runs each configured command as
//! its own check. In a Cargo repo `typecheck`, `test` and any target in `check-changed.cargo` are
//! scoped to the packages the changes reach. The goldens in `tests/changed/cases.json` are frozen.

pub(crate) mod cargo;
pub(crate) mod lint;
pub(crate) mod summary;

#[cfg(test)]
#[path = "cargo_tests.rs"]
mod cargo_tests;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

use ob_shellview::Vocabulary;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use ob_checkq::scope::{Rule, find_refusal};
use ob_shellview::{shell_quote, split_command};

use summary::{
    Failure, NxRun, Outcome, RERUN_CHANGED, Row, Summary, SummaryInput, build_summary,
    failures_by_file, js_trim, nx_rerun, outcome_of_exit, parse_nx_run,
};

/// The targets a run covers when `--targets` is not given.
pub(crate) const DEFAULT_TARGETS: [&str; 3] = ["lint", "typecheck", "test"];

/// What a test target gets to narrow it to the branch's changes: vitest's own `--changed`.
const DEFAULT_TEST_ARGS: [&str; 2] = ["--changed", "{base}"];

const TEST_TARGETS: [&str; 2] = ["test", "test:unit"];

/// Where a run's changes come from and what it runs.
#[derive(Debug, Clone)]
pub(crate) struct ChangedPlan {
    /// The tool names that read the planned commands.
    pub(crate) vocabulary: Vocabulary,
    pub(crate) repo: String,
    /// The ref the changes are measured against.
    pub(crate) base: String,
    /// Targets to run, in order.
    pub(crate) targets: Vec<String>,
    /// Whether the repo uses Nx (an `nx.json`).
    pub(crate) nx: bool,
    /// For a repo without Nx: the repo's `commands` by name.
    pub(crate) commands: BTreeMap<String, String>,
    /// Nx: run each changed project and target as its own check (the default).
    pub(crate) split: Option<bool>,
    /// Nx, split: words added to a `test` target; `{base}` is the plan's base ref.
    pub(crate) test_args: Option<Vec<String>>,
    /// A Cargo repo without Nx: commands by target that take `{packages}`.
    pub(crate) cargo: BTreeMap<String, String>,
    /// Files changed since the merge base with `base`; `None` when `cargo` is empty or git could not say.
    pub(crate) changed: Option<Vec<String>>,
    /// `check-changed.reach`: the packages a glob's files reach when they sit in none.
    pub(crate) reach: Vec<(String, Vec<String>)>,
    /// `check-scope.full-suite-recipes` under `enforce`: a Cargo target whose full command runs one is narrowed instead.
    pub(crate) full_suite: Vec<String>,
    pub(crate) per_package: bool,
    /// `check-scope.lint: changed`: how the `lint` target runs; `None` runs it like any other target.
    pub(crate) lint: Option<ChangedLint>,
}

/// The changed-files lint of one run.
#[derive(Debug, Clone)]
pub(crate) struct ChangedLint {
    /// The written [`lint::SCRIPT`].
    pub(crate) script: String,
    /// The worktree's path.
    pub(crate) root: String,
    /// The groups and the source files under no config; `None` when git could not list the changes.
    pub(crate) groups: Option<(Vec<lint::LintGroup>, Vec<String>)>,
}

/// One queued check with its output captured.
#[derive(Debug, Clone, Default)]
pub(crate) struct StepResult {
    pub(crate) code: i32,
    pub(crate) output: String,
    pub(crate) wall_ms: i64,
    /// Time spent waiting in the check queue, when the history says.
    pub(crate) queued_ms: Option<i64>,
    pub(crate) queued: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepKind {
    List,
    Target,
    /// A target run over everything because the change reaches it all, so only `--changed` can rerun it.
    FullTarget,
}

pub(crate) trait Deps {
    /// Run one command as its own check, its output captured.
    ///
    /// # Errors
    fn step(&self, cmd: &[String], kind: StepKind) -> StepResult;
    fn log(&self, line: &str);
    fn tree(&self) -> Option<String> {
        None
    }
}

fn say(deps: &dyn Deps, line: &str) {
    deps.log(&format!("overbridge check --changed: {line}"));
}

/// The project names `nx show projects --json` printed; warnings around the array are skipped.
pub(crate) fn parse_project_list(output: &str) -> Option<Vec<String>> {
    let start = output.find('[')?;
    let end = output.rfind(']')?;

    if end < start {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(output.get(start..=end)?).ok()?;

    parsed
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect()
}

/// The last non-blank lines of `output`.
fn tail(output: &str) -> Vec<String> {
    let kept: Vec<&str> = output
        .split('\n')
        .filter(|line| !js_trim(line).is_empty())
        .collect();

    kept.iter()
        .skip(kept.len().saturating_sub(3))
        .map(|line| (*line).to_owned())
        .collect()
}

/// The command of one project's target as its own check: a test target is narrowed to the branch's changes.
pub(crate) fn nx_step(plan: &ChangedPlan, project: &str, target: &str) -> Vec<String> {
    let narrow: Vec<String> = if TEST_TARGETS.contains(&target) {
        let words: Vec<String> = plan.test_args.clone().unwrap_or_else(|| {
            DEFAULT_TEST_ARGS
                .iter()
                .map(|word| (*word).to_owned())
                .collect()
        });

        words
            .iter()
            .map(|word| word.replace("{base}", &plan.base))
            .collect()
    } else {
        Vec::new()
    };
    let mut cmd = vec![
        "nx".to_owned(),
        "run".to_owned(),
        format!("{project}:{target}"),
        "--output-style=static".to_owned(),
    ];

    cmd.extend(narrow);

    cmd
}

struct Listing {
    planned: Vec<(String, String)>,
    rows: Vec<Row>,
    failures: Vec<Failure>,
    list_code: i32,
}

/// The affected projects of each target; a target that cannot be listed becomes a failed row.
fn list_planned(plan: &ChangedPlan, deps: &dyn Deps) -> Listing {
    let mut out = Listing {
        planned: Vec::new(),
        rows: Vec::new(),
        failures: Vec::new(),
        list_code: 0,
    };

    for target in &plan.targets {
        let cmd: Vec<String> = [
            "nx".to_owned(),
            "show".to_owned(),
            "projects".to_owned(),
            "--affected".to_owned(),
            format!("--base={}", plan.base),
            format!("--withTarget={target}"),
            "--json".to_owned(),
        ]
        .into();
        let listed = deps.step(&cmd, StepKind::List);
        let projects = if listed.code == 0 {
            parse_project_list(&listed.output)
        } else {
            None
        };
        let Some(projects) = projects else {
            say(
                deps,
                &format!(
                    "could not list the projects with `{target}` changed since {} (exit {})\n{}",
                    plan.base,
                    listed.code,
                    tail(&listed.output).join("\n")
                ),
            );
            out.list_code = if listed.code == 0 { 1 } else { listed.code };
            out.rows
                .push(Row::new("(list)", target, outcome_of_exit(out.list_code)));
            out.failures.push(Failure {
                file: "(list)".to_owned(),
                lines: tail(&listed.output),
            });
            continue;
        };

        out.planned.extend(
            projects
                .into_iter()
                .map(|project| (project, target.clone())),
        );
    }

    out
}

const fn exit_only(exit_code: i32) -> Summary {
    Summary {
        text: String::new(),
        exit_code,
    }
}

const fn outcome_of(result: &StepResult) -> Outcome {
    if result.queued {
        Outcome::Queued
    } else {
        outcome_of_exit(result.code)
    }
}

fn timed_row(project: &str, target: &str, outcome: Outcome, result: &StepResult) -> Row {
    let mut row = Row::new(project, target, outcome);

    row.duration_ms = Some(result.wall_ms);
    row.queue_wait_ms = result.queued_ms;

    row
}

/// The failure lines of one step: the output grouped by file.
fn step_failures(project: &str, target: &str, outcome: Outcome, output: &str) -> Vec<Failure> {
    failures_by_file(&NxRun {
        rows: vec![Row::new(project, target, outcome)],
        blocks: vec![(
            format!("{project}:{target}"),
            output.split('\n').map(str::to_owned).collect(),
        )],
    })
}

/// One check per changed project and target (`nx run p:t`), run to the end.
fn nx_split(plan: &ChangedPlan, deps: &dyn Deps) -> Summary {
    let Listing {
        planned,
        mut rows,
        mut failures,
        list_code,
    } = list_planned(plan, deps);
    let mut rerun: Vec<String> = Vec::new();
    let mut total = 0_i64;

    if planned.is_empty() && list_code != 0 {
        return exit_only(list_code);
    }
    if planned.is_empty() && rows.is_empty() {
        say(
            deps,
            &format!(
                "no project changed since {} has {}. Nothing to run",
                plan.base,
                plan.targets.join(", ")
            ),
        );

        return exit_only(0);
    }
    let names: Vec<String> = planned
        .iter()
        .map(|(project, target)| format!("{project}:{target}"))
        .collect();

    say(
        deps,
        &format!(
            "{} checks, one per project and target, each run to the end: {}",
            planned.len(),
            names.join(", ")
        ),
    );
    for (project, target) in &planned {
        let cmd = nx_step(plan, project, target);
        let result = deps.step(&cmd, StepKind::Target);
        let outcome = outcome_of(&result);

        total = total.saturating_add(result.wall_ms);
        rows.push(timed_row(project, target, outcome, &result));
        if !matches!(outcome, Outcome::Pass | Outcome::Queued) {
            rerun.push(cmd.join(" "));
            failures.extend(step_failures(project, target, outcome, &result.output));
        }
    }

    build_summary(&SummaryInput {
        repo: &plan.repo,
        rows: &rows,
        failures: &failures,
        rerun: &rerun,
        total_ms: Some(total),
    })
}

fn nx_run_many(plan: &ChangedPlan, deps: &dyn Deps) -> Summary {
    let cmd: Vec<String> = [
        "nx".to_owned(),
        "show".to_owned(),
        "projects".to_owned(),
        "--affected".to_owned(),
        format!("--base={}", plan.base),
        "--json".to_owned(),
    ]
    .into();
    let listed = deps.step(&cmd, StepKind::List);
    let projects = if listed.code == 0 {
        parse_project_list(&listed.output)
    } else {
        None
    };
    let Some(projects) = projects else {
        say(
            deps,
            &format!(
                "could not list the projects changed since {} (exit {})\n{}",
                plan.base,
                listed.code,
                tail(&listed.output).join("\n")
            ),
        );

        return exit_only(if listed.code == 0 { 1 } else { listed.code });
    };

    if projects.is_empty() {
        say(
            deps,
            &format!("no project changed since {}. Nothing to run", plan.base),
        );

        return exit_only(0);
    }
    let targets = plan.targets.join(" ");
    let joined = projects.join(",");

    say(
        deps,
        &format!(
            "{} changed projects, running {} to the end: {}",
            projects.len(),
            plan.targets.join(", "),
            projects.join(", ")
        ),
    );
    let mut run_cmd = vec!["nx".to_owned(), "run-many".to_owned(), "-t".to_owned()];

    run_cmd.extend(plan.targets.iter().cloned());
    run_cmd.extend([
        "-p".to_owned(),
        joined.clone(),
        "--output-style=static".to_owned(),
    ]);
    let run = deps.step(&run_cmd, StepKind::Target);
    let parsed = parse_nx_run(&run.output);
    let outcome = outcome_of(&run);
    let mut rows: Vec<Row> = parsed
        .rows
        .iter()
        .map(|row| Row {
            queue_wait_ms: run.queued_ms,
            ..row.clone()
        })
        .collect();
    let mut failures = failures_by_file(&parsed);
    let whole = timed_row("(run)", &plan.targets.join("+"), outcome, &run);

    if outcome == Outcome::Queued {
        return build_summary(&SummaryInput {
            repo: &plan.repo,
            rows: &[whole],
            failures: &[],
            rerun: &[],
            total_ms: Some(run.wall_ms),
        });
    }
    if outcome != Outcome::Pass && !rows.iter().any(|row| row.outcome != Outcome::Pass) {
        // killed, timed out, or nx failed before naming a task: say so instead of reporting a pass
        rows.push(whole);
        failures.push(Failure {
            file: "(run)".to_owned(),
            lines: tail(&run.output),
        });
    }
    let rerun = if outcome == Outcome::Pass {
        Vec::new()
    } else if outcome == Outcome::Fail && parsed.rows.iter().any(|row| row.outcome != Outcome::Pass)
    {
        nx_rerun(&rows)
    } else {
        vec![format!(
            "nx run-many -t {targets} -p {joined} --output-style=static"
        )]
    };

    build_summary(&SummaryInput {
        repo: &plan.repo,
        rows: &rows,
        failures: &failures,
        rerun: &rerun,
        total_ms: Some(run.wall_ms),
    })
}

fn nx_changed(plan: &ChangedPlan, deps: &dyn Deps) -> Summary {
    if plan.split == Some(false) {
        nx_run_many(plan, deps)
    } else {
        nx_split(plan, deps)
    }
}

/// How much of the Cargo workspace the plan's changes reach, saying why when it is everything, and then the packages a
/// narrowed run covers, when the changes and the workspace could be listed.
fn cargo_reach(plan: &ChangedPlan, deps: &dyn Deps) -> Reached {
    let mut narrowed = None;
    let mut direct = None;
    let reach = match plan.changed.as_deref() {
        None => cargo::Reach::All(format!(
            "git could not list the changes since {}",
            plan.base
        )),
        Some([]) => cargo::Reach::Nothing,
        Some(changed) => {
            let cmd = cargo::METADATA.map(str::to_owned);
            let listed = deps.step(&cmd, StepKind::List);

            if listed.code == 0 {
                narrowed = cargo::narrowed(&listed.output, changed, &plan.reach);
                direct = cargo::direct(&listed.output, changed, &plan.reach);
                cargo::reach(&listed.output, changed, &plan.reach)
            } else {
                cargo::Reach::All(format!("`cargo metadata` exited {}", listed.code))
            }
        }
    };

    if let cargo::Reach::All(why) = &reach {
        say(deps, &format!("not scoping to packages: {why}"));
    }

    Reached {
        reach,
        narrowed,
        direct,
    }
}

struct Reached {
    reach: cargo::Reach,
    narrowed: Option<BTreeSet<String>>,
    direct: Option<BTreeSet<String>>,
}

/// Whether `command` runs a `just` recipe in `full_suite`.
fn runs_full_suite(command: &str, full_suite: &[String], vocabulary: Vocabulary) -> bool {
    split_command(command).is_ok_and(|segments| {
        segments.iter().any(|words| {
            find_refusal(
                (words, vocabulary),
                usize::MAX,
                Some(full_suite),
                &HashMap::<String, String>::new(),
                false,
            )
            .is_some_and(|refusal| refusal.rule == Rule::FullSuite)
        })
    })
}

/// The command of each target that has one, and whether a target was skipped.
fn planned_commands(plan: &ChangedPlan, deps: &dyn Deps) -> (Vec<Step>, bool) {
    let scoped = plan
        .targets
        .iter()
        .any(|target| plan.cargo.contains_key(target));
    let reach = scoped.then(|| cargo_reach(plan, deps));
    let mut planned = Vec::new();
    let mut skipped = false;

    for target in &plan.targets {
        let configured = plan.commands.get(target).filter(|text| !text.is_empty());
        let Some((template, reached)) = plan.cargo.get(target).zip(reach.as_ref()) else {
            match configured {
                Some(command) => {
                    planned.push(Step::whole(plan, target, command.clone(), StepKind::Target));
                }
                None => say(
                    deps,
                    &format!("{} has no `commands.{target}`. Skipped it", plan.repo),
                ),
            }
            continue;
        };

        let Reached {
            reach,
            narrowed,
            direct,
        } = reached;
        let narrow = match (reach, narrowed, configured) {
            (cargo::Reach::All(_), Some(names), Some(command))
                if runs_full_suite(command, &plan.full_suite, plan.vocabulary) =>
            {
                if names.is_empty() {
                    skipped = true;
                    say(
                        deps,
                        &format!("no changed file is in a package. Left `{target}` to CI"),
                    );
                    continue;
                }
                say(
                    deps,
                    &format!(
                        "`{command}` is a full-suite recipe: `{target}` runs only the packages below, CI runs the rest"
                    ),
                );

                Some(cargo::Reach::Packages(names.clone()))
            }
            _ => None,
        };
        let reach = narrow.as_ref().unwrap_or(reach);

        if let Some(command) = cargo::command(template, reach, configured.map(String::as_str)) {
            let kind = match reach {
                cargo::Reach::All(_) => StepKind::FullTarget,
                cargo::Reach::Nothing | cargo::Reach::Packages(_) => StepKind::Target,
            };

            let parts = direct
                .as_ref()
                .filter(|_| plan.per_package && kind == StepKind::Target)
                .and_then(|direct| cargo::split(&words_of(&command)?, Some(direct)));

            match parts {
                Some(parts) => planned.extend(
                    parts
                        .into_iter()
                        .map(|part| Step::part(target, part, StepKind::Target)),
                ),
                None => planned.push(Step::whole(plan, target, command, kind)),
            }
        } else {
            skipped = true;
            say(
                deps,
                &format!("nothing changed since {}. Skipped `{target}`", plan.base),
            );
        }
    }

    (planned, skipped)
}

struct Step {
    project: String,
    target: String,
    command: String,
    kind: StepKind,
}

impl Step {
    fn whole(plan: &ChangedPlan, target: &str, command: String, kind: StepKind) -> Self {
        Self {
            project: plan.repo.clone(),
            target: target.to_owned(),
            command,
            kind,
        }
    }

    fn part(target: &str, part: cargo::Split, kind: StepKind) -> Self {
        Self {
            project: part.label,
            target: target.to_owned(),
            command: shell_join(&part.words),
            kind,
        }
    }
}

fn shell_join(words: &[String]) -> String {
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

fn words_of(command: &str) -> Option<Vec<String>> {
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

pub(crate) fn check_split(repo: &str, parts: Vec<cargo::Split>, deps: &dyn Deps) -> i32 {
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

fn commands_changed(plan: &ChangedPlan, deps: &dyn Deps) -> Summary {
    let (planned, skipped) = planned_commands(plan, deps);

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

    run_steps(&plan.repo, &plan.base, &planned, deps).summary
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
    let others = match other_linters(plan, deps) {
        Ok(others) => others,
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

/// The changed Nx projects whose `lint` target is not `ESLint`, so it still runs.
fn other_linters(plan: &ChangedPlan, deps: &dyn Deps) -> Result<Vec<Step>, i32> {
    if !plan.nx {
        return Ok(Vec::new());
    }
    let listing = [
        "nx",
        "show",
        "projects",
        "--affected",
        &format!("--base={}", plan.base),
        "--withTarget=lint",
        "--json",
    ]
    .map(str::to_owned);
    let listed = deps.step(&listing, StepKind::List);
    let Some(projects) = (listed.code == 0)
        .then(|| parse_project_list(&listed.output))
        .flatten()
    else {
        say(
            deps,
            &format!(
                "could not list the projects with a lint target (exit {}). Lint did not run",
                listed.code
            ),
        );

        return Err(listed.code.max(1));
    };

    Ok(projects
        .into_iter()
        .filter(|project| {
            let show = ["nx", "show", "project", project, "--json"].map(str::to_owned);

            !lint::runs_eslint(&deps.step(&show, StepKind::List).output, plan.vocabulary)
        })
        .map(|project| {
            let words = ["nx".to_owned(), "run".to_owned(), format!("{project}:lint")];

            Step {
                command: shell_join(&words),
                project,
                target: LINT_TARGET.to_owned(),
                kind: StepKind::FullTarget,
            }
        })
        .collect())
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
pub(crate) fn check_changed(plan: &ChangedPlan, deps: &dyn Deps) -> i32 {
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
            // a Cargo lint covers other files than ESLint does
            .filter(|target| *target != LINT_TARGET || plan.cargo.contains_key(LINT_TARGET))
            .cloned()
            .collect(),
        ..plan.clone()
    };

    let configured =
        |target: &String| plan.commands.contains_key(target) || plan.cargo.contains_key(target);

    if rest.targets.is_empty() || (!plan.nx && !rest.targets.iter().any(configured)) {
        return linted;
    }

    worst(linted, check_targets(&rest, deps))
}

fn check_targets(plan: &ChangedPlan, deps: &dyn Deps) -> i32 {
    let result = if plan.nx {
        nx_changed(plan, deps)
    } else {
        commands_changed(plan, deps)
    };

    if !result.text.is_empty() {
        deps.log(&result.text);
    }

    result.exit_code
}
