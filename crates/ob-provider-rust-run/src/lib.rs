//! The check planner port implemented for Cargo: a target runs on the packages the changes reach.

mod cargo;
#[cfg(test)]
mod recorded_tests;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ob_check::changed::summary::Summary;
use ob_check::changed::{
    ChangedPlan, Deps, Lookup, Planner, Step, StepKind, configured_step, run_planned, say, words_of,
};
use ob_check::counts::Format;
use ob_check::targets::{name, positionals, values};
use ob_checkq::scope::{Rule, find_refusal};
use ob_shellview::{Vocabulary, invocations, split_command};
use serde_json::Value;

use cargo::Reach;

pub const PLANNER: Planner = Planner {
    detects: |dir| dir.join("Cargo.toml").exists(),
    lists_projects: false,
    templates: |settings| cargo::commands(entries(settings)),
    changed,
    other_linters: |_, _| Ok(Vec::new()),
    split: cargo::split,
    compiles: cargo::compiles,
    targets,
    counts,
    heavy,
    graph_build: None,
    run_env,
    compiles_with,
    brings_jobs,
    scope_env: &[],
    plans_step: |_| false,
    profile: None,
    spec_targets,
    build_dir_env: Some("CARGO_TARGET_DIR"),
};

/// `cargo` flags whose value is the next word.
const TARGET_VALUE_FLAGS: [&str; 6] = [
    "--color",
    "--config",
    "--manifest-path",
    "--target-dir",
    "-Z",
    "-C",
];
/// `cargo` subcommands that neither compile nor run tests.
const LIGHT_CARGO: &[&str] = &[
    "add",
    "clean",
    "deny",
    "fetch",
    "fmt",
    "generate-lockfile",
    "help",
    "locate-project",
    "machete",
    "metadata",
    "remove",
    "search",
    "sort",
    "tree",
    "update",
    "version",
];
/// `cargo` flags before the subcommand whose value is the next word.
const LIGHT_VALUE_FLAGS: &[&str] = &["--color", "--config", "-C", "-Z"];

/// The job and test-thread caps of a run, except those the caller exports.
fn run_env(jobs: Option<u64>, vars: Lookup<'_>) -> Vec<(String, String)> {
    let keys = [
        "CARGO_BUILD_JOBS",
        "NEXTEST_TEST_THREADS",
        "RUST_TEST_THREADS",
    ];

    jobs.map_or_else(Vec::new, |count| {
        keys.iter()
            .filter(|key| vars(key).is_none_or(|value| value.is_empty()))
            .map(|key| ((*key).to_owned(), count.to_string()))
            .collect()
    })
}

/// Whether the command runs cargo, itself or through a `just` recipe.
fn compiles_with(argv: &[String], vocabulary: Vocabulary) -> bool {
    invocations(argv, 0, vocabulary)
        .iter()
        .any(|inv| !inv.is_package_script && matches!(inv.program.as_str(), "cargo" | "just"))
}

fn brings_jobs(argv: &[String], vars: Lookup<'_>) -> bool {
    vars("CARGO_MAKEFLAGS").is_some_and(|flags| flags.contains("--jobserver"))
        || vars("CARGO_BUILD_JOBS").is_some_and(|value| !value.is_empty())
        || argv
            .iter()
            .any(|arg| arg.starts_with("-j") || arg.starts_with("--jobs"))
}

/// The values of the `--test` flags of `command`.
fn spec_targets(command: &[String]) -> Vec<String> {
    let split = command
        .iter()
        .zip(command.iter().skip(1))
        .filter(|(flag, _)| *flag == "--test")
        .map(|(_, value)| value.as_str());
    let joined = command
        .iter()
        .filter_map(|word| word.strip_prefix("--test="));

    split.chain(joined).map(str::to_owned).collect()
}

fn targets(program: &str, args: &[String]) -> Option<(String, Vec<String>)> {
    (program == "cargo").then(|| {
        let sub = positionals(args, &TARGET_VALUE_FLAGS)
            .first()
            .copied()
            .unwrap_or_default();
        let packages = values(args, &["-p", "--package"])
            .filter_map(name)
            .collect();

        (format!("cargo {sub}"), packages)
    })
}

fn counts(tool: &str) -> Option<&'static [Format]> {
    match tool {
        "cargo test" => Some(&[Format::Libtest, Format::Rustc]),
        "cargo nextest" => Some(&[Format::Nextest, Format::Rustc]),
        "cargo clippy" | "cargo build" | "cargo check" => Some(&[Format::Rustc]),
        _ => None,
    }
}

/// Whether `cargo` compiles or runs tests: anything but formatting, reading or editing manifests.
fn heavy(program: &str, args: &[String]) -> Option<bool> {
    (program == "cargo").then(|| {
        positionals(args, LIGHT_VALUE_FLAGS)
            .into_iter()
            .find(|word| !word.contains('='))
            .is_some_and(|sub| !LIGHT_CARGO.contains(&sub))
    })
}

/// The `check-changed.cargo` entries by target; `false` is `None`.
fn entries(settings: &Value) -> BTreeMap<String, Option<String>> {
    settings
        .get("cargo")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(key, word)| (key.clone(), word.as_str().map(str::to_owned)))
        .collect()
}

/// `check-changed.reach` as glob and packages.
fn reach_of(settings: &Value) -> Vec<(String, Vec<String>)> {
    settings
        .get("reach")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(glob, names)| {
            let names = names.as_array().into_iter().flatten();

            (
                glob.clone(),
                names
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect(),
            )
        })
        .collect()
}

fn changed(plan: &ChangedPlan, deps: &dyn Deps) -> Summary {
    let (planned, skipped) = planned_commands(plan, deps);

    run_planned(plan, &planned, skipped, deps)
}

/// How much of the Cargo workspace the plan's changes reach, saying why when it is everything, and then the packages a
/// narrowed run covers, when the changes and the workspace could be listed.
fn cargo_reach(plan: &ChangedPlan, deps: &dyn Deps) -> Reached {
    let globs = reach_of(&plan.settings);
    let mut narrowed = None;
    let mut direct = None;
    let reach = match plan.changed.as_deref() {
        None => Reach::All(format!(
            "git could not list the changes since {}",
            plan.base
        )),
        Some([]) => Reach::Nothing,
        Some(changed) => {
            let cmd = cargo::METADATA.map(str::to_owned);
            let listed = deps.step(&cmd, StepKind::List);

            if listed.code == 0 {
                narrowed = cargo::narrowed(&listed.output, changed, &globs);
                direct = cargo::direct(&listed.output, changed, &globs);
                cargo::reach(&listed.output, changed, &globs)
            } else {
                Reach::All(format!("`cargo metadata` exited {}", listed.code))
            }
        }
    };

    if let Reach::All(why) = &reach {
        say(deps, &format!("not scoping to packages: {why}"));
    }

    Reached {
        reach,
        narrowed,
        direct,
    }
}

struct Reached {
    reach: Reach,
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
        .any(|target| plan.templates.contains_key(target));
    let reach = scoped.then(|| cargo_reach(plan, deps));
    let mut planned = Vec::new();
    let mut skipped = false;

    for target in &plan.targets {
        let configured = plan.commands.get(target).filter(|text| !text.is_empty());
        let Some((template, reached)) = plan.templates.get(target).zip(reach.as_ref()) else {
            planned.extend(configured_step(plan, target, deps));
            continue;
        };

        let Reached {
            reach,
            narrowed,
            direct,
        } = reached;
        let narrow = match (reach, narrowed, configured) {
            (Reach::All(_), Some(names), Some(command))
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

                Some(Reach::Packages(names.clone()))
            }
            _ => None,
        };
        let reach = narrow.as_ref().unwrap_or(reach);

        if let Some(command) = cargo::command(template, reach, configured.map(String::as_str)) {
            let kind = match reach {
                Reach::All(_) => StepKind::FullTarget,
                Reach::Nothing | Reach::Packages(_) => StepKind::Target,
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
