//! `check --changed`: every step is a plain check whose output goes to a file in the workspace's tmp folder, then into the summary.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use ob_checkq::run::system_clock_ms;
use ob_env::Env;
use ob_proto::history::CheckRunMode;
use ob_provider::Registry;
use serde_json::Value;

use crate::args::Parsed;
use crate::changed::{Deps, StepKind, StepResult};
use crate::flow::{Exit, Io, WakeRun, run_with};
use crate::flow_git::worktree_tree;
use crate::record;

/// The prefix of a refusal.
const REFUSAL: &str = "overbridge: ";

/// The checks of one `--changed` run.
pub(super) struct Runner<'run> {
    pub(super) env: &'run Env,
    /// The command line's repo, workspace and time limit.
    pub(super) at: &'run Parsed,
    pub(super) ws: &'run str,
    pub(super) repo: &'run str,
    /// Where the step output files go.
    pub(super) dir: PathBuf,
    pub(super) providers: Registry,
    pub(super) planners: &'static [crate::changed::Planner],
    pub(super) vars: &'run dyn Fn(&str) -> Option<String>,
    pub(super) worklist: crate::worklist_facts::Worklist,
    pub(super) log: RefCell<&'run mut dyn FnMut(&str)>,
    pub(super) count: Cell<usize>,
    /// The batch the wakes of the target steps join.
    pub(super) batch: String,
    /// Whether a target step has left the agent's turn: later ones are detached at once.
    pub(super) detached: Cell<bool>,
    pub(super) tree_of: Option<&'run Path>,
    pub(super) direct: bool,
}

/// A line of a step's log: a refusal is held back for the summary, anything else goes on at once.
fn route(line: &str, held: &mut Vec<String>, log: &dyn Fn(&str)) {
    if line.starts_with(REFUSAL) {
        held.push(line.to_owned());
    } else {
        log(line);
    }
}

/// The queue wait of the last check this workspace recorded since `since`.
fn queued_ms(meta: &Path, ws: &str, since: i64) -> Option<i64> {
    let text = std::fs::read_to_string(record::history_file(&meta.join("history"), ws)).ok()?;

    text.split('\n')
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .rfind(|found| {
            found.get("kind").and_then(Value::as_str) == Some("check")
                && found
                    .get("at")
                    .and_then(Value::as_i64)
                    .is_some_and(|at| at >= since)
        })
        .and_then(|found| found.get("queuedMs").and_then(Value::as_i64))
}

impl Deps for Runner<'_> {
    fn step(&self, cmd: &[String], kind: StepKind) -> StepResult {
        let number = self.count.get();

        self.count.set(number.saturating_add(1));
        let file = self
            .dir
            .join(format!("check-changed-{}-{number}.out", std::process::id()));
        let started = system_clock_ms();
        let asked = Parsed {
            repo: Some(self.repo.to_owned()),
            command: cmd.to_vec(),
            ..self.at.clone()
        };
        let parsed = if self.direct {
            asked
        } else {
            Parsed {
                dir: None,
                quiet: false,
                tail: None,
                grep: None,
                force: true,
                fresh: false,
                mode: CheckRunMode::Changed,
                ..asked
            }
        };
        let mut held: Vec<String> = Vec::new();
        let wake = (kind != StepKind::List).then(|| WakeRun {
            batch: self.batch.clone(),
            detach_now: self.detached.get(),
            queued: Cell::new(false),
        });
        let exit = {
            let mut sink = |line: &str| route(line, &mut held, &|text| self.log(text));
            let io = Io {
                providers: self.providers,
                planners: self.planners,
                vars: self.vars,
                worklist: self.worklist,
                stdout_file: (!self.direct).then_some(file.as_path()),
                wake: wake.as_ref(),
                from_changed: !self.direct,
            };

            run_with(self.env, &parsed, io, &mut sink)
        };
        let Exit::Code(code) = exit;
        // a refusal (scope, chain, time limit) is this step's failure, not the end of the run
        let refusal = held
            .last()
            .filter(|_| code == 1)
            .map(|line| line.trim_start_matches(REFUSAL).to_owned());

        if refusal.is_none() {
            for line in &held {
                self.log(line);
            }
        }
        let output = refusal.unwrap_or_else(|| {
            std::fs::read(&file).ok().map_or_else(String::new, |bytes| {
                String::from_utf8_lossy(&bytes).into_owned()
            })
        });

        drop(std::fs::remove_file(&file));
        let queued = code == 75 && wake.as_ref().is_some_and(|found| found.queued.get());

        if queued {
            self.detached.set(true);
        }

        StepResult {
            code,
            output,
            wall_ms: system_clock_ms().saturating_sub(started),
            queued_ms: queued_ms(&self.env.meta(), self.ws, started),
            queued,
        }
    }

    fn log(&self, line: &str) {
        (self.log.borrow_mut())(line);
    }

    fn tree(&self) -> Option<String> {
        worktree_tree(self.tree_of?)
    }
}
