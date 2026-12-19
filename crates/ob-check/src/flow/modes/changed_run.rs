//! `check --changed`: every step is a plain check whose output goes to a file in the workspace's tmp folder, then into the summary.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use ob_checkq::run::system_clock_ms;
use ob_cli::Env;
use serde_json::Value;

use crate::args::Parsed;
use crate::changed::{Deps, StepKind, StepResult};
use crate::flow::{Exit, run_plain};
use crate::graph::Fallback;
use crate::record;

/// What a refusal of `overbridge check` starts with.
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
    pub(super) vars: &'run dyn Fn(&str) -> Option<String>,
    pub(super) log: RefCell<&'run mut dyn FnMut(&str)>,
    pub(super) count: Cell<usize>,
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
    fn step(&self, cmd: &[String], _kind: StepKind) -> Result<StepResult, Fallback> {
        let number = self.count.get();

        self.count.set(number.saturating_add(1));
        let file = self
            .dir
            .join(format!("check-changed-{}-{number}.out", std::process::id()));
        let started = system_clock_ms();
        let parsed = Parsed {
            repo: Some(self.repo.to_owned()),
            dir: None,
            force: true,
            fresh: false,
            quiet: false,
            tail: None,
            grep: None,
            command: cmd.to_vec(),
            ..self.at.clone()
        };
        let mut held: Vec<String> = Vec::new();
        let exit = {
            let mut sink = |line: &str| route(line, &mut held, &|text| self.log(text));

            run_plain(self.env, &parsed, Some(&file), self.vars, &mut sink)
        };
        let Exit::Code(code) = exit else {
            return Err(Fallback);
        };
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

        Ok(StepResult {
            code,
            output,
            wall_ms: system_clock_ms().saturating_sub(started),
            queued_ms: queued_ms(&self.env.meta(), self.ws, started),
            queued: false,
        })
    }

    fn log(&self, line: &str) {
        (self.log.borrow_mut())(line);
    }
}
