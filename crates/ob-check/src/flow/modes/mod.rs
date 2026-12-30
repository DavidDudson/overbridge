//! The mode runs of `check`: `--assertions`, `--changed`, `--pre-commit` and `--graph-build`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_cli::Env;
use ob_git::{GitFailure, RepoSpec};
use ob_proto::history::CheckRunMode;
use serde_json::Value;

use ob_checkq::run::system_clock_ms;
use ob_checkq::scope::find_lint_refusal;
use ob_shellview::split_command;

use super::{Exit, Sources, enforced_full_suite, refused, run_plain, stopped};
use crate::args::{self, Mode, ModeRun, Parsed, Target};
use crate::assertions::{Deps, GateMode, Settings, run_assertions};
use crate::changed::{
    ChangedLint, ChangedPlan, DEFAULT_TARGETS, cargo, check_changed, check_split, lint,
};
use crate::fails_on_base;
use crate::flow_git::{git_in, run_bounded};
use crate::graph::{GraphBuild, OrderOptions, Steps, graph_build};

mod changed_run;
mod pre_commit;
#[cfg(test)]
mod tests;

use crate::worklist_facts::Worklist;
use changed_run::Runner;

/// How long the default branch lookup may run.
const DEFAULT_BRANCH_LIMIT: Duration = Duration::from_secs(30);
/// The largest diff or listing read.
const GIT_MAX_BYTES: usize = 256 * 1024 * 1024;
/// How long one `git` call of the gate may run.
const GIT_TIMEOUT_MS: u64 = 30_000;

/// Why the default branch of a repo could not be found.
#[derive(Debug, thiserror::Error)]
pub(super) enum BaseError {
    #[error("repos.toml: {0}")]
    Registry(String),
    #[error("unknown repo '{repo}'. Register it with `overbridge repo add {repo} <url>`")]
    Unknown { repo: String },
    #[error("repos.toml: repos.{repo} has no url")]
    NoUrl { repo: String },
    #[error("{0}")]
    Git(#[from] GitFailure),
}

/// The registered repo's default branch, else the bare clone's HEAD.
fn default_branch(env: &Env, repo: &str) -> Result<String, BaseError> {
    let spec = repo_spec(env, repo)?;

    Ok(ob_git::default_branch(
        &env.root,
        &spec,
        DEFAULT_BRANCH_LIMIT,
    )?)
}

/// The `repos.toml` entry of `repo`.
pub(super) fn repo_spec(env: &Env, repo: &str) -> Result<RepoSpec, BaseError> {
    let text = std::fs::read_to_string(env.root.join("repos.toml")).unwrap_or_default();
    let table: toml::Table = text
        .parse()
        .map_err(|fault: toml::de::Error| BaseError::Registry(fault.message().to_owned()))?;
    let entry = table
        .get("repos")
        .and_then(|repos| repos.get(repo))
        .ok_or_else(|| BaseError::Unknown {
            repo: repo.to_owned(),
        })?;
    let url = entry
        .get("url")
        .and_then(toml::Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| BaseError::NoUrl {
            repo: repo.to_owned(),
        })?;
    Ok(RepoSpec {
        name: repo.to_owned(),
        url: url.to_owned(),
        default_branch: entry
            .get("default_branch")
            .and_then(toml::Value::as_str)
            .map(str::to_owned),
    })
}

/// What a branch of `ws` is measured against: the branch its claim was cut from, else the default.
fn base_of(env: &Env, ws: &str, repo: &str) -> Result<String, BaseError> {
    let branch = ob_cli::env::claim_base(&env.root, ws, repo)
        .map_or_else(|| default_branch(env, repo), Ok)?;

    Ok(format!("origin/{branch}"))
}

/// The gate's reads of a worktree.
struct Worktree<'log> {
    dir: PathBuf,
    log: RefCell<&'log mut dyn FnMut(&str)>,
}

impl Deps for Worktree<'_> {
    fn git(&self, args: &[&str]) -> Option<String> {
        let mut cmd = git_in(&self.dir);
        cmd.args(args);

        run_bounded(cmd, GIT_TIMEOUT_MS, GIT_MAX_BYTES)
    }

    fn read_file(&self, path: &str) -> Option<String> {
        std::fs::read(self.dir.join(path))
            .ok()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    fn log(&self, line: &str) {
        (self.log.borrow_mut())(line);
    }
}

fn gate_mode(config: &Value) -> GateMode {
    match config
        .pointer("/checkAssertions/mode")
        .and_then(Value::as_str)
    {
        Some("fail") => GateMode::Fail,
        Some("off") => GateMode::Off,
        _ => GateMode::Warn,
    }
}

fn assertions(env: &Env, args: &ModeRun, log: &mut dyn FnMut(&str)) -> Exit {
    let target = args::locate(env, &args.at).and_then(|located| args::load(env, &located));
    let target = match target {
        Ok(found) => found,
        Err(stop) => return stopped(log, stop),
    };
    let base = match &args.base {
        Some(base) => base.clone(),
        None => match base_of(env, &target.ws, &target.repo) {
            Ok(base) => base,
            Err(fault) => return refused(log, &fault.to_string()),
        },
    };
    let settings = Settings {
        base,
        mode: gate_mode(&target.config),
        helpers: target
            .config
            .pointer("/checkAssertions/helpers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|word| word.as_str().map(str::to_owned))
            .collect(),
    };
    let deps = Worktree {
        dir: Path::new(&target.dir).to_path_buf(),
        log: RefCell::new(log),
    };

    Exit::Code(run_assertions(&settings, &deps))
}

/// The plain checks a graph build runs, each as its own queued check.
struct Plain<'run> {
    env: &'run Env,
    at: &'run Parsed,
    vars: &'run dyn Fn(&str) -> Option<String>,
    worklist: Worklist,
    log: RefCell<&'run mut dyn FnMut(&str)>,
}

impl Steps for Plain<'_> {
    fn step(&self, cmd: &[String], stdout: Option<&Path>) -> i32 {
        // a step that prints to a file is always run: a pass on this tree would leave the file empty
        let parsed = Parsed {
            dir: None,
            fresh: false,
            quiet: false,
            tail: None,
            grep: None,
            force: self.at.force || stdout.is_some(),
            command: cmd.to_vec(),
            mode: CheckRunMode::GraphBuild,
            ..self.at.clone()
        };

        let Exit::Code(code) = run_plain(
            self.env,
            &parsed,
            stdout,
            Sources {
                vars: self.vars,
                worklist: self.worklist,
            },
            *self.log.borrow_mut(),
        );

        code
    }

    fn read(&self, file: &Path) -> Option<Value> {
        serde_json::from_slice(&std::fs::read(file).ok()?).ok()
    }

    fn remove(&self, file: &Path) {
        drop(std::fs::remove_file(file));
    }

    fn log(&self, line: &str) {
        (self.log.borrow_mut())(line);
    }
}

fn graph(
    env: &Env,
    args: &ModeRun,
    target: &str,
    sources: Sources<'_>,
    log: &mut dyn FnMut(&str),
) -> Exit {
    let ws = args
        .at
        .ws
        .clone()
        .or_else(|| env.name.clone())
        .filter(|name| !name.is_empty());
    let Some(ws) = ws else {
        return refused(
            log,
            "not inside a workspace. Either cd into one or pass --ws <name>",
        );
    };
    let dir = env.root.join(".overbridge").join("tmp").join(&ws);

    if let Err(fault) = std::fs::create_dir_all(&dir) {
        return refused(log, &format!("cannot create {}: {fault}", dir.display()));
    }
    let graph_file = dir.join(format!("nx-graph-{}.json", std::process::id()));
    let affected_file = dir.join(format!("nx-graph-{}.json.affected", std::process::id()));
    let build = GraphBuild {
        target: target.to_owned(),
        order: OrderOptions {
            projects: args.projects.clone(),
            only: args.only,
        },
        affected: args.affected,
        base: args.base.clone(),
        graph_file,
        affected_file,
    };
    let steps = Plain {
        env,
        at: &args.at,
        vars: sources.vars,
        worklist: sources.worklist,
        log: RefCell::new(log),
    };

    Exit::Code(graph_build(&build, &steps))
}

/// `check-changed.reach` as glob and packages.
fn reach_of(config: &Value) -> Vec<(String, Vec<String>)> {
    config
        .pointer("/checkChanged/reach")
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

/// The strings of the object at `pointer`, by name.
fn string_map(config: &Value, pointer: &str) -> BTreeMap<String, String> {
    config
        .pointer(pointer)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, word)| word.as_str().map(|word| (key.clone(), word.to_owned())))
        .collect()
}

/// The `check-changed.cargo` entries by target; `false` is `None`.
fn cargo_entries(config: &Value) -> BTreeMap<String, Option<String>> {
    config
        .pointer("/checkChanged/cargo")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(key, word)| (key.clone(), word.as_str().map(str::to_owned)))
        .collect()
}

/// The files that differ from the merge base with `base`, untracked ones included; both sides of a rename.
fn changed_since(dir: &Path, base: &str) -> Option<Vec<String>> {
    let read = |args: &[&str]| {
        let mut cmd = git_in(dir);
        cmd.args(args);

        run_bounded(cmd, GIT_TIMEOUT_MS, GIT_MAX_BYTES)
    };
    let tracked = read(&[
        "diff",
        "--name-only",
        "--no-renames",
        "-z",
        "--merge-base",
        base,
    ])?;
    let untracked = read(&["ls-files", "--others", "--exclude-standard", "-z"])?;

    Some(
        tracked
            .split('\0')
            .chain(untracked.split('\0'))
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

fn write_lint_script(dir: &Path) -> Result<String, String> {
    let path = dir.join("eslint-changed.mjs");

    std::fs::write(&path, lint::SCRIPT)
        .map_err(|fault| format!("cannot write {}: {fault}", path.display()))?;

    Ok(path.to_string_lossy().into_owned())
}

/// The assertion gate first, then every changed project's checks and one summary.
fn changed(env: &Env, args: &ModeRun, sources: Sources<'_>, log: &mut dyn FnMut(&str)) -> Exit {
    let target = args::locate(env, &args.at).and_then(|located| args::load(env, &located));
    let target = match target {
        Ok(found) => found,
        Err(stop) => return stopped(log, stop),
    };
    let dir = env.root.join(".overbridge").join("tmp").join(&target.ws);

    if let Err(fault) = std::fs::create_dir_all(&dir) {
        return refused(log, &format!("cannot create {}: {fault}", dir.display()));
    }
    let Exit::Code(gate) = assertions(env, args, log);
    let base = match &args.base {
        Some(base) => base.clone(),
        None => match base_of(env, &target.ws, &target.repo) {
            Ok(base) => base,
            Err(fault) => return refused(log, &fault.to_string()),
        },
    };
    let words = |pointer: &str| -> Option<Vec<String>> {
        target
            .config
            .pointer(pointer)
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|word| word.as_str().map(str::to_owned))
                    .collect()
            })
    };
    let nx = target.dir.join("nx.json").exists();
    let cargo = if !nx && target.dir.join("Cargo.toml").exists() {
        cargo::commands(cargo_entries(&target.config))
    } else {
        BTreeMap::new()
    };
    let commands = string_map(&target.config, "/commands");
    let lints_changed = lint::changed_only(&target.config, ob_proc::next_major())
        && (nx || replaces_lint(commands.get("lint"), !cargo.is_empty()));
    let changed = (!cargo.is_empty() || lints_changed)
        .then(|| changed_since(&target.dir, &base))
        .flatten();
    let lint = match lints_changed.then(|| write_lint_script(&dir)).transpose() {
        Ok(script) => script.map(|script| ChangedLint {
            script,
            groups: changed
                .as_deref()
                .map(|files| lint::group(files, &|path| target.dir.join(path).is_file())),
        }),
        Err(fault) => return refused(log, &fault),
    };
    let plan = ChangedPlan {
        repo: target.repo.clone(),
        base,
        targets: args.targets.clone().unwrap_or_else(|| {
            DEFAULT_TARGETS
                .iter()
                .map(|word| (*word).to_owned())
                .collect()
        }),
        nx,
        commands,
        split: target
            .config
            .pointer("/checkChanged/split")
            .and_then(Value::as_bool),
        test_args: words("/checkChanged/testArgs"),
        cargo,
        changed,
        reach: reach_of(&target.config),
        full_suite: enforced_full_suite(&target.config),
        per_package: splits_packages(&target.config),
        lint,
    };
    let runner = Runner {
        env,
        at: &args.at,
        ws: &target.ws,
        repo: &target.repo,
        dir,
        vars: sources.vars,
        worklist: sources.worklist,
        log: RefCell::new(log),
        count: Cell::new(0),
        batch: format!("{}-{}", system_clock_ms(), std::process::id()),
        detached: Cell::new(false),
        tree_of: splits_packages(&target.config).then_some(target.dir.as_path()),
        direct: false,
    };

    match check_changed(&plan, &runner) {
        0 => Exit::Code(gate),
        code => Exit::Code(code),
    }
}

/// The command becomes one queued `fails-on-base` run against the merge base.
fn fails_on_base(
    env: &Env,
    args: &ModeRun,
    sources: Sources<'_>,
    log: &mut dyn FnMut(&str),
) -> Exit {
    let target = args::locate(env, &args.at).and_then(|located| args::load(env, &located));
    let target = match target {
        Ok(found) => found,
        Err(stop) => return stopped(log, stop),
    };
    let base = match &args.base {
        Some(base) => base.clone(),
        None => match base_of(env, &target.ws, &target.repo) {
            Ok(base) => base,
            Err(fault) => return refused(log, &fault.to_string()),
        },
    };
    let mut cmd = git_in(&target.dir);
    cmd.args(["merge-base", "--end-of-options", &base, "HEAD"]);
    let Some(sha) = run_bounded(cmd, GIT_TIMEOUT_MS, GIT_MAX_BYTES) else {
        return refused(log, &format!("no merge base of {base} and HEAD"));
    };
    let Some(own) = std::env::current_exe()
        .ok()
        .and_then(|path| path.into_os_string().into_string().ok())
    else {
        return refused(log, "cannot find the overbridge binary");
    };
    let head = [
        own.as_str(),
        fails_on_base::COMMAND,
        "--base",
        sha.trim(),
        "--",
    ];
    let parsed = Parsed {
        command: head
            .iter()
            .map(|word| (*word).to_owned())
            .chain(args.at.command.iter().cloned())
            .collect(),
        ..args.at.clone()
    };

    run_plain(env, &parsed, None, sources, log)
}

pub(super) fn split_of(env: &Env, at: &Parsed) -> Option<(Target, Vec<cargo::Split>)> {
    let parts = cargo::split(&at.command, None)?;
    let located = args::locate(env, at).ok()?;
    let target = args::load(env, &located).ok()?;

    splits_packages(&target.config).then_some((target, parts))
}

pub(super) fn split(
    env: &Env,
    at: &Parsed,
    (target, parts): (Target, Vec<cargo::Split>),
    sources: Sources<'_>,
    log: &mut dyn FnMut(&str),
) -> Exit {
    let dir = env.root.join(".overbridge").join("tmp").join(&target.ws);

    if let Err(fault) = std::fs::create_dir_all(&dir) {
        return refused(log, &format!("cannot create {}: {fault}", dir.display()));
    }
    let runner = Runner {
        env,
        at,
        ws: &target.ws,
        repo: &target.repo,
        dir,
        vars: sources.vars,
        worklist: sources.worklist,
        log: RefCell::new(log),
        count: Cell::new(0),
        batch: format!("{}-{}", system_clock_ms(), std::process::id()),
        detached: Cell::new(false),
        tree_of: Some(&target.dir),
        direct: true,
    };

    Exit::Code(check_split(&target.repo, parts, &runner))
}

fn splits_packages(config: &Value) -> bool {
    config.get("checkSplit").and_then(Value::as_bool) == Some(true)
}

pub(super) fn run(
    env: &Env,
    args: &ModeRun,
    sources: Sources<'_>,
    log: &mut dyn FnMut(&str),
) -> Exit {
    match &args.mode {
        Mode::Assertions => assertions(env, args, log),
        Mode::FailsOnBase => fails_on_base(env, args, sources, log),
        Mode::GraphBuild(target) => graph(env, args, target, sources, log),
        Mode::Changed => changed(env, args, sources, log),
        Mode::PreCommit => pre_commit::run(env, args, sources, log),
    }
}

/// Without Nx the changed-only lint stands in for a whole-project `commands.lint`, or for none, so another linter stays.
fn replaces_lint(command: Option<&String>, cargo: bool) -> bool {
    let Some(command) = command else {
        return !cargo;
    };

    split_command(command).is_ok_and(|segments| {
        segments
            .iter()
            .any(|words| find_lint_refusal(words).is_some())
    })
}

#[cfg(test)]
mod lint_tests {
    use super::replaces_lint;

    #[test]
    fn changed_lint_replaces_no_command_or_a_whole_project_one() {
        for (command, cargo, expected) in [
            (None, false, true),
            (None, true, false),
            (Some("eslint ."), false, true),
            (Some("eslint src/a.ts"), false, false),
            (Some("ruff check"), false, false),
        ] {
            let command = command.map(str::to_owned);

            assert_eq!(
                replaces_lint(command.as_ref(), cargo),
                expected,
                "{command:?} {cargo}"
            );
        }
    }
}
