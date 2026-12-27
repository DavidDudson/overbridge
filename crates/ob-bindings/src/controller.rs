//! Pane bindings state: the open prompt, its row, and one run at a time. The pane runs what a step starts and calls
//! [`Controller::finish`] when it ends.

use ob_config::key_owner;
use ob_termtext::Input;

use crate::prompt::{Prompt, PromptStep, prompt_chunk, prompt_line};
use crate::types::{BindingPane, KeyBinding, binding_for, is_binding_key};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The pane handles the key itself.
    Pass,
    /// An empty message clears the footer.
    Note { message: String, error: bool },
    /// The pane draws [`Controller::prompt_text`].
    Prompt,
    /// Call [`Controller::finish`] when the run ends.
    Start {
        binding: Box<KeyBinding>,
        row: String,
        input: Option<String>,
    },
}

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
    /// `noun` names a row in a footer: `ticket`, `PR`.
    #[must_use]
    pub const fn new(pane: BindingPane, noun: &'static str) -> Self {
        Self {
            pane,
            noun,
            prompting: None,
            running: None,
        }
    }

    /// The rest of an input chunk then goes to the prompt.
    #[must_use]
    pub const fn prompting(&self) -> bool {
        self.prompting.is_some()
    }

    #[must_use]
    pub const fn prompt(&self) -> Option<&Prompt> {
        self.prompting.as_ref()
    }

    #[must_use]
    pub fn prompt_text(&self) -> Option<String> {
        self.prompting
            .as_ref()
            .map(|prompt| prompt_line(&format!("{}: ", prompt.label), prompt))
    }

    /// A second run waits for it.
    #[must_use]
    pub const fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn finish(&mut self) {
        self.running = None;
    }

    fn busy_note(&self, label: &str) -> Step {
        note(format!(
            "{label}: {} is still running, try again once it ends",
            self.running.as_deref().unwrap_or("a binding")
        ))
    }

    /// `reload` re-reads the config; it runs only for a key a binding may take, never on a draw.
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

    /// The text goes to the row the prompt was opened on, or to none when `has_row` says it left the list.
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
                "{}: that {} left the list. Nothing was done",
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
