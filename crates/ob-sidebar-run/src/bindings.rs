//! The new-workspace run and the root config's key bindings.

use std::fs::File;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ob_bindings::{
    BINDING_TIMEOUT_MS, BindingPane, BindingTarget, Controller, KeyBinding, Outcome, Step,
    binding_env, run_outcome, send_target_of, send_text_of,
};
use ob_pane::Input as PaneInput;
use ob_sidebar::{BindingHost, BusyVerb, FileText, Footer, Input, Prompt, card_id, read_top_cache};

use crate::group::wait_group;
use crate::runner::{ChildRunner, Ends};

/// Puts a message in a workspace's inbox; the error is why it failed.
type Sender<'a> = dyn Fn(&str, &str) -> Result<(), String> + 'a;

/// The config's bindings and the facts a `send` checks first.
pub struct Facts<'a> {
    /// Re-reads changed bindings; returns them and the load fault.
    pub reload: Box<dyn FnMut() -> (Vec<KeyBinding>, Option<String>) + 'a>,
    /// The ticket on the pane's own card.
    pub item: Box<dyn Fn() -> Option<String> + 'a>,
    pub iceboxed: Box<dyn Fn(&str) -> bool + 'a>,
    pub deliver: Box<Sender<'a>>,
    /// `OVERBRIDGE_ROOT` and `OVERBRIDGE_SELF`, which every `run` binding gets.
    pub env: Vec<(String, String)>,
}

/// The ticket on the pane's own card, read from its workspace's top cache on each call.
pub fn own_item(
    top: impl Fn(&str) -> Option<serde_json::Value> + 'static,
    own: &str,
) -> Box<dyn Fn() -> Option<String>> {
    let own = own.to_owned();

    Box::new(move || {
        let held = top(&own)?.to_string();
        let (cache, fault) = read_top_cache(&FileText::Text(held));

        fault.is_none().then(|| card_id(&cache.head)).flatten()
    })
}

impl std::fmt::Debug for Facts<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Facts").finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct Job {
    /// None when the command ran past its limit.
    wait: JoinHandle<Option<ExitStatus>>,
    label: String,
    errors: PathBuf,
}

/// The code `run_outcome` reads: 124, a time limit, for a command that ran past it, and -1 for one a signal ended.
fn exit_code(ended: Option<ExitStatus>) -> i32 {
    ended.map_or(124, |status| status.code().unwrap_or(-1))
}

/// Holds the open prompt, the single allowed run and the new-workspace child.
pub struct MuxBindings<'a> {
    own: &'a str,
    meta: &'a Path,
    controller: Controller,
    facts: Facts<'a>,
    bindings: Vec<KeyBinding>,
    job: Option<Job>,
    starts: ChildRunner,
    fault: Option<Footer>,
}

impl std::fmt::Debug for MuxBindings<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("MuxBindings")
            .field("own", &self.own)
            .finish_non_exhaustive()
    }
}

fn note(message: String, error: bool) -> Footer {
    if message.is_empty() {
        Footer::Idle
    } else if error {
        Footer::Error { message }
    } else {
        Footer::Note { message }
    }
}

fn outcome_footer(outcome: Outcome) -> Footer {
    note(outcome.message, !outcome.ok)
}

fn failed(label: &str, why: &str) -> Outcome {
    Outcome {
        ok: false,
        message: format!("{label}: {why}"),
    }
}

fn pane_input(input: &Input) -> PaneInput {
    match input {
        Input::Key { key } => PaneInput::Key(key.clone()),
        Input::Click { col, row } => PaneInput::Click {
            col: *col,
            row: *row,
        },
    }
}

impl<'a> MuxBindings<'a> {
    /// `program` runs `overbridge`; a run's stderr is kept in `meta` while it runs.
    #[must_use]
    pub fn new(own: &'a str, meta: &'a Path, program: &[String], facts: Facts<'a>) -> Self {
        Self {
            own,
            meta,
            controller: Controller::new(BindingPane::Sidebar, "tab"),
            facts,
            bindings: Vec::new(),
            job: None,
            starts: ChildRunner::new(program.to_vec()),
            fault: None,
        }
    }

    pub fn finished(&mut self) -> Option<Footer> {
        if let Some(footer) = self.fault.take() {
            return Some(footer);
        }

        if let Some(done) = self.ended() {
            self.controller.finish();

            return Some(done);
        }

        self.starts.finished()
    }

    fn ended(&mut self) -> Option<Footer> {
        let job = self.job.as_mut()?;
        if !job.wait.is_finished() {
            return None;
        }
        let job = self.job.take()?;
        let status = job.wait.join().ok().map_or(-1, exit_code);
        let stderr = std::fs::read_to_string(&job.errors).unwrap_or_default();
        let outcome = run_outcome(&job.label, status, &stderr);

        // the file is only a pipe that a background process cannot hold open
        let _removed = std::fs::remove_file(&job.errors);

        Some(outcome_footer(outcome))
    }

    fn target(&self) -> BindingTarget {
        BindingTarget {
            name: Some(self.own.to_owned()),
            item: (self.facts.item)(),
            ..BindingTarget::default()
        }
    }

    fn step_footer(&mut self, step: Step) -> Option<Footer> {
        match step {
            Step::Pass => None,
            Step::Note { message, error } => Some(note(message, error)),
            Step::Prompt => self.controller.prompt().map(|open| Footer::Prompt {
                prompt: Prompt {
                    text: open.text.clone(),
                    id: None,
                    binding: Some(open.binding.clone()),
                    label: Some(open.label.clone()),
                    row: Some(open.row.clone()),
                },
            }),
            Step::Start { binding, input, .. } => Some(self.begin(&binding, input.as_deref())),
        }
    }

    /// A `run` continues as a child; other bindings finish at once.
    fn begin(&mut self, binding: &KeyBinding, input: Option<&str>) -> Footer {
        let text = input.map(str::trim);
        let target = self.target();
        let outcome = if binding.prompt.is_some() && text.is_none_or(str::is_empty) {
            failed(&binding.label, "no text entered; not run")
        } else if let Some(command) = &binding.run {
            match self.spawn(binding, command, &target, text) {
                Ok(()) => {
                    return Footer::Busy {
                        id: binding.label.clone(),
                        verb: Some(BusyVerb::Running),
                    };
                }
                Err(why) => failed(&binding.label, &why.to_string()),
            }
        } else {
            self.send(binding, &target, text)
        };

        self.controller.finish();

        outcome_footer(outcome)
    }

    fn spawn(
        &mut self,
        binding: &KeyBinding,
        command: &str,
        target: &BindingTarget,
        text: Option<&str>,
    ) -> std::io::Result<()> {
        std::fs::create_dir_all(self.meta)?;

        let errors = self.meta.join(format!("sidebar-binding-{}.err", self.own));
        let sink = File::create(&errors)?;
        let mut child = Command::new("sh")
            .args(["-c", command])
            .process_group(0)
            .envs(
                self.facts
                    .env
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str())),
            )
            .envs(binding_env(target, text))
            .env("OVERBRIDGE_CALLER", "tui")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(sink))
            .spawn()?;

        // its own thread, so the limit holds between ticks
        let limit = Duration::from_millis(BINDING_TIMEOUT_MS);
        let wait = thread::spawn(move || wait_group(&mut child, limit));

        self.job = Some(Job {
            wait,
            label: binding.label.clone(),
            errors,
        });

        Ok(())
    }

    fn send(&self, binding: &KeyBinding, target: &BindingTarget, text: Option<&str>) -> Outcome {
        let label = &binding.label;
        let typed = send_text_of(binding, text);

        if typed.is_empty() {
            return failed(label, "nothing to send");
        }

        let Some(to) = send_target_of(binding, target) else {
            return failed(
                label,
                "no workspace holds this row. Set `to` on the binding",
            );
        };

        if (self.facts.iceboxed)(&to) {
            return failed(
                label,
                &format!("{to} is iceboxed, so no agent is running. Thaw it first"),
            );
        }

        match (self.facts.deliver)(&to, &typed) {
            Ok(()) => Outcome {
                ok: true,
                message: format!("{label}: sent to {to}"),
            },
            Err(why) => failed(label, &why),
        }
    }
}

impl BindingHost for MuxBindings<'_> {
    fn run_start(&mut self, repo: &str, id: &str) {
        self.fault = self.starts.start(
            &format!("overbridge start {repo} {id}"),
            Ends::Footer,
            &["start", repo, id],
        );
    }

    fn binding_press(&mut self, key: &str) -> Option<Footer> {
        let row = self.own;
        let facts = &mut self.facts;
        let mut read = None;
        let step = self.controller.press(key, Some(row), || {
            let (list, fault) = (facts.reload)();

            read = Some(list.clone());

            (list, fault)
        });

        if let Some(list) = read {
            self.bindings = list;
        }

        self.step_footer(step)
    }

    fn binding_feed(&mut self, inputs: &[Input]) -> Footer {
        let typed: Vec<PaneInput> = inputs.iter().map(pane_input).collect();
        let own = self.own;
        let step = self
            .controller
            .feed(&typed, &self.bindings, |row| row == own);

        self.step_footer(step).unwrap_or(Footer::Idle)
    }

    fn binding_busy(&self) -> bool {
        self.controller.running()
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt as _;
    use std::process::ExitStatus;

    use super::exit_code;

    #[test]
    fn a_command_past_its_limit_reads_as_a_timeout() {
        // raw wait statuses: exit 3 is 3 << 8, a TERM death is 15
        let codes =
            [None, Some(3 << 8), Some(15)].map(|raw| exit_code(raw.map(ExitStatus::from_raw)));

        assert_eq!(codes, [124, 3, -1]);
    }
}
