//! The new-workspace run and the root config's key bindings (`runStart`, `runBinding` of `src/bindings-run.ts`, `keys` of `src/sidebar.ts`).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use ob_bindings::{
    BINDING_TIMEOUT_MS, BindingPane, BindingTarget, Controller, KeyBinding, Outcome, Step,
    binding_env, run_outcome, send_target_of, send_text_of,
};
use ob_pane::Input as PaneInput;
use ob_sidebar::{BindingHost, BusyVerb, FileText, Footer, Input, Prompt, card_id, read_top_cache};

use crate::runner::{ChildRunner, Ends};

/// Types a line into a workspace's agent pane; the words it failed with.
type Typer<'a> = dyn Fn(&str, &str) -> Result<(), String> + 'a;

/// What a binding reads of the world: the config's bindings and the facts a `send` checks before it types.
pub struct Facts<'a> {
    /// Reads the root config's bindings again when it changed: the bindings and the load fault.
    pub reload: Box<dyn FnMut() -> (Vec<KeyBinding>, Option<String>) + 'a>,
    /// The ticket the pane's own card names.
    pub item: Box<dyn Fn() -> Option<String> + 'a>,
    pub iceboxed: Box<dyn Fn(&str) -> bool + 'a>,
    /// Whether the workspace's agent is asking the user something.
    pub waiting: Box<dyn Fn(&str) -> bool + 'a>,
    /// Types a line into the workspace's agent pane.
    pub type_text: Box<Typer<'a>>,
    /// `OVERBRIDGE_ROOT` and `OVERBRIDGE_SELF`, which every `run` binding gets.
    pub env: Vec<(String, String)>,
}

/// The ticket the pane's own card names, read from its workspace's top cache each time a binding asks.
pub fn own_item(meta: &Path, own: &str) -> Box<dyn Fn() -> Option<String>> {
    let file = meta.join("top").join(format!("{own}.json"));

    Box::new(move || {
        let text = std::fs::read_to_string(&file).ok()?;
        let (cache, fault) = read_top_cache(&FileText::Text(text));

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
    child: Child,
    label: String,
    errors: PathBuf,
}

/// One sidebar's bindings: the prompt a binding opens, the one run allowed at a time, and the new-workspace child.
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
    /// The bindings of the sidebar of tab `own`; `program` runs `overbridge`, and a run's stderr is kept in `meta` while it goes.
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

    /// The footer a run that has ended leaves, if one has.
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
        let status = match job.child.try_wait() {
            Ok(None) => return None,
            Ok(Some(status)) => status.code().unwrap_or(-1),
            Err(why) => {
                let label = job.label.clone();

                self.job = None;

                return Some(outcome_footer(failed(&label, &why.to_string())));
            }
        };
        let stderr = std::fs::read_to_string(&job.errors).unwrap_or_default();
        let outcome = run_outcome(&job.label, status, &stderr);

        // the file is only a pipe that a background process cannot hold open
        let _removed = std::fs::remove_file(&job.errors);
        self.job = None;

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

    /// Carries out `binding`: a `run` goes on as a child, anything else ends at once.
    fn begin(&mut self, binding: &KeyBinding, input: Option<&str>) -> Footer {
        let text = input.map(str::trim);
        let target = self.target();
        let outcome = if binding.prompt.is_some() && text.is_none_or(str::is_empty) {
            failed(&binding.label, "nothing typed, so nothing done")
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
        // timeout(1) stops the whole group at the limit and exits 124
        let child = Command::new("timeout")
            .args([
                "-k",
                "1",
                &BINDING_TIMEOUT_MS.div_euclid(1000).to_string(),
                "sh",
                "-c",
                command,
            ])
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

        self.job = Some(Job {
            child,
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

        // a leading ! runs a shell command in the agent's own TUI, outside every tool call the guard sees
        if typed.starts_with('!') {
            return failed(
                label,
                "refused, text starting with '!' would run a shell command outside the guard",
            );
        }

        let Some(to) = send_target_of(binding, target) else {
            return failed(
                label,
                "no workspace holds this row; set `to` on the binding",
            );
        };

        if (self.facts.iceboxed)(&to) {
            return failed(
                label,
                &format!("{to} is iceboxed, so no agent is running; thaw it first"),
            );
        }

        // the Enter that submits the text would answer a dialog the user cannot see from here
        if (self.facts.waiting)(&to) {
            return failed(
                label,
                &format!("{to} is asking you something; answer it there first"),
            );
        }

        match (self.facts.type_text)(&to, &typed) {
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
