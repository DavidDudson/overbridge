//! The check planner port implemented for Nx.

mod graph;
mod output;
mod profile;
#[cfg(test)]
mod recorded_tests;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use ob_check::changed::summary::{
    Failure, Outcome, Row, Summary, SummaryInput, build_summary, failures_by_file, outcome_of_exit,
};
use ob_check::changed::{
    ChangedPlan, Deps, Planner, Profile, Step, StepKind, exit_only, outcome_of, say, shell_join,
    step_failures, tail, timed_row,
};
use ob_check::targets::{name, positionals};
use ob_shellview::Vocabulary;
use serde_json::Value;

pub use output::{nx_rerun, parse_nx_run};

pub const PLANNER: Planner = Planner {
    detects: |dir| dir.join("nx.json").exists(),
    lists_projects: true,
    templates: |_| BTreeMap::new(),
    changed,
    other_linters,
    split: |_, _| None,
    compiles: |_| false,
    targets,
    counts: |_| None,
    heavy,
    graph_build: Some(graph::graph_build),
    run_env: |_, _| Vec::new(),
    compiles_with: |_, _| false,
    brings_jobs: |_, _| false,
    scope_env: &["NX_SKIP_NX_CACHE"],
    plans_step: |argv| matches!(argv, [nx, run, ..] if nx == "nx" && run == "run"),
    profile: Some(Profile {
        env: "NX_PROFILE",
        dir: "nx-profile",
        value: profile::env_value,
        stats: |text, started_ms, vars| {
            let daemon = vars("NX_DAEMON").and_then(|value| value.parse().ok());

            profile::stats(text, started_ms, daemon)
        },
    }),
    spec_targets: |_| Vec::new(),
    build_dir_env: None,
};

/// `nx` subcommands that only read the project graph or configuration.
const LIGHT_NX: &[&str] = &[
    "graph",
    "show",
    "list",
    "report",
    "reset",
    "daemon",
    "format:check",
    "format:write",
    "format",
    "connect",
    "login",
    "logout",
    "init",
    "--version",
    "-v",
    "--help",
    "-h",
];

/// Whether `nx` runs tasks rather than reading the project graph or configuration.
fn heavy(program: &str, args: &[String]) -> Option<bool> {
    (program == "nx").then(|| {
        args.iter()
            .find(|word| !word.starts_with('-') || *word == "--version" || *word == "--help")
            .is_none_or(|first| !LIGHT_NX.contains(&first.as_str()))
    })
}

/// Every word each of `flags` takes, up to the next flag or `--`, split on commas.
fn lists(args: &[String], flags: &[&str]) -> Vec<String> {
    let own = args.split(|word| word == "--").next().unwrap_or_default();

    own.iter()
        .enumerate()
        .flat_map(|(at, word)| {
            let (flag, inline) = word
                .split_once('=')
                .map_or((word.as_str(), None), |(flag, value)| (flag, Some(value)));
            let listed = flags.contains(&flag);
            let rest = own
                .iter()
                .skip(at.saturating_add(1))
                .take_while(move |next| listed && inline.is_none() && !next.starts_with('-'))
                .map(String::as_str);

            inline.filter(|_| listed).into_iter().chain(rest)
        })
        .flat_map(|value| value.split(','))
        .filter_map(name)
        .collect()
}

/// Whether `word` may be the value of the flag before it.
fn follows_flag(args: &[String], word: &str) -> bool {
    args.iter()
        .zip(args.iter().skip(1))
        .any(|(before, next)| next == word && before.starts_with('-') && !before.contains('='))
}

/// The task and projects of one `nx` call.
fn nx_targets(args: &[String]) -> (String, Vec<String>) {
    let words = positionals(
        args,
        &[
            "-t",
            "--target",
            "--targets",
            "-p",
            "--projects",
            "-c",
            "--configuration",
            "--base",
            "--head",
            "--exclude",
            "--parallel",
            "--maxParallel",
            "--output-style",
            "--outputStyle",
        ],
    );
    let first = words.first().copied().unwrap_or_default();
    let (task, projects) = match first {
        "run" => {
            let mut parts = words.get(1).copied().unwrap_or_default().split(':');
            let project = parts.next().and_then(name);

            (
                parts.next().unwrap_or_default().to_owned(),
                project.into_iter().collect(),
            )
        }
        "run-many" | "affected" => (
            lists(args, &["-t", "--target", "--targets"]).join("+"),
            lists(args, &["-p", "--projects"]),
        ),
        task => (
            task.to_owned(),
            words
                .get(1)
                .copied()
                .filter(|project| !follows_flag(args, project))
                .and_then(name)
                .into_iter()
                .collect(),
        ),
    };

    (format!("nx {task}"), projects)
}

fn targets(program: &str, args: &[String]) -> Option<(String, Vec<String>)> {
    (program == "nx").then(|| nx_targets(args))
}

/// What a test target gets to narrow it to the branch's changes: vitest's own `--changed`.
const DEFAULT_TEST_ARGS: [&str; 2] = ["--changed", "{base}"];

const TEST_TARGETS: [&str; 2] = ["test", "test:unit"];

const LINT_TARGET: &str = "lint";

/// The project names `nx show projects --json` printed; warnings around the array are skipped.
pub(crate) fn parse_project_list(output: &str) -> Option<Vec<String>> {
    let start = output.find('[')?;
    let end = output.rfind(']')?;

    if end < start {
        return None;
    }
    let parsed: Value = serde_json::from_str(output.get(start..=end)?).ok()?;

    parsed
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect()
}

/// The command of one project's target as its own check: a test target is narrowed to the branch's changes.
pub fn nx_step(plan: &ChangedPlan, project: &str, target: &str) -> Vec<String> {
    let narrow: Vec<String> = if TEST_TARGETS.contains(&target) {
        let words: Vec<String> = plan
            .settings
            .get("testArgs")
            .and_then(Value::as_array)
            .map_or_else(
                || {
                    DEFAULT_TEST_ARGS
                        .iter()
                        .map(|word| (*word).to_owned())
                        .collect()
                },
                |list| {
                    list.iter()
                        .filter_map(|word| word.as_str().map(str::to_owned))
                        .collect()
                },
            );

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

fn changed(plan: &ChangedPlan, deps: &dyn Deps) -> Summary {
    if plan.settings.get("split").and_then(Value::as_bool) == Some(false) {
        nx_run_many(plan, deps)
    } else {
        nx_split(plan, deps)
    }
}

/// The changed Nx projects whose `lint` target is not `ESLint`, so it still runs.
fn other_linters(plan: &ChangedPlan, deps: &dyn Deps) -> Result<Vec<Step>, i32> {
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

            !runs_eslint(&deps.step(&show, StepKind::List).output, plan.vocabulary)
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

/// Whether an Nx project's `lint` target, from `nx show project --json`, is an `ESLint` run the script stands in for.
pub fn runs_eslint(project: &str, vocabulary: Vocabulary) -> bool {
    let parsed: Option<Value> = project
        .find('{')
        .zip(project.rfind('}'))
        .and_then(|(start, end)| project.get(start..=end))
        .and_then(|json| serde_json::from_str(json).ok());
    let Some(target) = parsed
        .as_ref()
        .and_then(|json| json.pointer("/targets/lint"))
    else {
        return false;
    };

    match target.get("executor").and_then(Value::as_str) {
        Some("nx:run-commands") => target
            .pointer("/options/command")
            .and_then(Value::as_str)
            .is_some_and(|command| ob_check::changed::lint::is_eslint_command(command, vocabulary)),
        Some(executor) => executor.contains("eslint") || executor == "@nx/linter:lint",
        None => false,
    }
}
