//! The mode runs of `check`: `--assertions`, and the ones that wait for their own port (`--changed`, `--pre-commit`, `--graph-build`).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_cli::Env;
use ob_git::{GitFailure, RepoSpec};
use serde_json::Value;

use super::{Exit, refused, stopped};
use crate::args::{self, Mode, ModeRun};
use crate::assertions::{Deps, GateMode, Settings, run_assertions};
use crate::flow_git::{git_in, run_bounded};

/// How long the default branch lookup may run.
const DEFAULT_BRANCH_LIMIT: Duration = Duration::from_secs(30);
/// The largest diff or listing read.
const GIT_MAX_BYTES: usize = 256 * 1024 * 1024;
/// How long one `git` call of the gate may run.
const GIT_TIMEOUT_MS: u64 = 30_000;

/// Why the default branch of a repo could not be found.
#[derive(Debug, thiserror::Error)]
enum BaseError {
    #[error("repos.toml: {0}")]
    Registry(String),
    #[error("unknown repo '{repo}'; register it with `overbridge repo add {repo} <url>`")]
    Unknown { repo: String },
    #[error("repos.toml: repos.{repo} has no url")]
    NoUrl { repo: String },
    #[error("{0}")]
    Git(#[from] GitFailure),
}

/// `getRepo` and `git.defaultBranch`: the registered repo's default branch, else the bare clone's HEAD.
fn default_branch(env: &Env, repo: &str) -> Result<String, BaseError> {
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
    let spec = RepoSpec {
        name: repo.to_owned(),
        url: url.to_owned(),
        default_branch: entry
            .get("default_branch")
            .and_then(toml::Value::as_str)
            .map(str::to_owned),
    };

    Ok(ob_git::default_branch(
        &env.root,
        &spec,
        DEFAULT_BRANCH_LIMIT,
    )?)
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

/// `checkAssertionsCmd`.
fn assertions(env: &Env, args: &ModeRun, log: &mut dyn FnMut(&str)) -> Exit {
    let target = args::locate(env, &args.at).and_then(|located| args::load(env, &located));
    let target = match target {
        Ok(found) => found,
        Err(stop) => return stopped(log, stop),
    };
    let base = match &args.base {
        Some(base) => base.clone(),
        None => match default_branch(env, &target.repo) {
            Ok(branch) => format!("origin/{branch}"),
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

/// Run a mode of `check`: the exit code, or a fallback for a mode this crate does not run yet.
pub(super) fn run(env: &Env, args: &ModeRun, log: &mut dyn FnMut(&str)) -> Exit {
    match args.mode {
        Mode::Assertions => assertions(env, args, log),
        Mode::Changed | Mode::PreCommit | Mode::GraphBuild(_) => Exit::Fallback,
    }
}
