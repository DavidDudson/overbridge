//! How a pane runs its bindings (`src/binding-controller.ts`): the prompt a binding opens, the row it was opened on and the one
//! run allowed at a time. Pure: the pane runs what a step says to start and calls [`Controller::finish`] when it ends.

use ob_config::key_owner;
use ob_pane::Input;

use crate::prompt::{Prompt, PromptStep, prompt_chunk, prompt_line};
use crate::types::{BindingPane, KeyBinding, binding_for, is_binding_key};

/// What a key or an input chunk did, for the pane to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Not a binding: the pane handles the key itself.
    Pass,
    /// A footer line; `error` draws it as one. An empty message clears the footer.
    Note { message: String, error: bool },
    /// The prompt opened or was edited; the pane draws [`Controller::prompt_text`].
    Prompt,
    /// Run `binding` on the row `row` names, with the prompt's text; call [`Controller::finish`] when it ends.
    Start {
        binding: Box<KeyBinding>,
        row: String,
        input: Option<String>,
    },
}

/// A pane's bindings state.
#[derive(Debug, Clone)]
pub struct Controller {
    pane: BindingPane,
    noun: &'static str,
    prompting: Option<Prompt>,
    running: Option<String>,
}

const fn note(message: String) -> Step {
    Step::Note {
        message,
        error: true,
    }
}

impl Controller {
    /// A controller for `pane`; `noun` is what a row is called in a footer: `ticket`, `PR`.
    #[must_use]
    pub const fn new(pane: BindingPane, noun: &'static str) -> Self {
        Self {
            pane,
            noun,
            prompting: None,
            running: None,
        }
    }

    /// Whether a prompt is open, so the rest of an input chunk goes to it.
    #[must_use]
    pub const fn prompting(&self) -> bool {
        self.prompting.is_some()
    }

    /// The open prompt, with the row it was opened on.
    #[must_use]
    pub const fn prompt(&self) -> Option<&Prompt> {
        self.prompting.as_ref()
    }

    /// The open prompt as one footer line (question, text, cursor).
    #[must_use]
    pub fn prompt_text(&self) -> Option<String> {
        self.prompting
            .as_ref()
            .map(|prompt| prompt_line(&format!("{}: ", prompt.label), prompt))
    }

    /// Whether a run is going: a second one waits for it.
    #[must_use]
    pub const fn running(&self) -> bool {
        self.running.is_some()
    }

    /// A run ended.
    pub fn finish(&mut self) {
        self.running = None;
    }

    fn busy_note(&self, label: &str) -> Step {
        note(format!(
            "{label}: {} is still running, try again once it ends",
            self.running.as_deref().unwrap_or("a binding")
        ))
    }

    /// A key the pane does not bind itself, with the id of the selected row (none in an empty list). `reload` re-reads the config
    /// and gives the bindings and the load fault; it runs only for a key a binding may take, never on a draw.
    pub fn press(
        &mut self,
        key: &str,
        row: Option<&str>,
        reload: impl FnOnce() -> (Vec<KeyBinding>, Option<String>),
    ) -> Step {
        if !is_binding_key(key) || key_owner(self.pane.name(), key).is_some() {
            return Step::Pass;
        }
        let (bindings, fault) = reload();
        let Some(binding) = binding_for(&bindings, key) else {
            return fault.map_or(Step::Pass, note);
        };

        if self.running.is_some() {
            return self.busy_note(&binding.label);
        }
        let Some(row) = row else {
            return note(format!("{}: no {} selected", binding.label, self.noun));
        };

        if let Some(question) = &binding.prompt {
            self.prompting = Some(Prompt {
                text: String::new(),
                binding: binding.key.clone(),
                label: question.clone(),
                row: row.to_owned(),
            });

            return Step::Prompt;
        }

        self.start(binding.clone(), row.to_owned(), None)
    }

    fn start(&mut self, binding: KeyBinding, row: String, input: Option<String>) -> Step {
        self.running = Some(binding.label.clone());

        Step::Start {
            binding: Box::new(binding),
            row,
            input,
        }
    }

    /// The rest of an input chunk while the prompt is open. `bindings` are the pane's now, `has_row` says whether a row is still in
    /// the list: the text goes to the row the prompt was opened on, or to none.
    pub fn feed(
        &mut self,
        inputs: &[Input],
        bindings: &[KeyBinding],
        has_row: impl Fn(&str) -> bool,
    ) -> Step {
        let Some(open) = self.prompting.take() else {
            return Step::Pass;
        };

        match prompt_chunk(&open, inputs) {
            PromptStep::Edit(prompt) => {
                self.prompting = Some(prompt);

                Step::Prompt
            }
            PromptStep::Cancel => Step::Note {
                message: String::new(),
                error: false,
            },
            PromptStep::Submit(prompt) => self.submit(&prompt, bindings, has_row),
        }
    }

    fn submit(
        &mut self,
        prompt: &Prompt,
        bindings: &[KeyBinding],
        has_row: impl Fn(&str) -> bool,
    ) -> Step {
        let Some(binding) = binding_for(bindings, &prompt.binding) else {
            return note(format!("no binding on {} any more", prompt.binding));
        };

        if !has_row(&prompt.row) {
            return note(format!(
                "{}: that {} left the list; not done",
                binding.label, self.noun
            ));
        }

        if self.running.is_some() {
            return self.busy_note(&binding.label);
        }

        self.start(
            binding.clone(),
            prompt.row.clone(),
            Some(prompt.text.clone()),
        )
    }
}
