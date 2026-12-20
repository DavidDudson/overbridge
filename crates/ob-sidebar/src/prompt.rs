//! One input chunk applied to an open one-line prompt (`promptInput`, `promptChunk` of `src/prompt.ts`).
//!
//! Every key goes here while a prompt is open, so `q`, `j` and digits are typed, not pane keys. Esc and Ctrl-C cancel; clicks and
//! arrows do nothing.

use crate::footer::Prompt;
use crate::input::Input;

/// What a chunk did to the prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptStep {
    Edit(Prompt),
    Cancel,
    Submit(Prompt),
}

fn is_printable(key: &str) -> bool {
    let mut chars = key.chars();

    matches!((chars.next(), chars.next()), (Some(ch), None) if ch >= ' ' && ch != '\u{7f}')
}

fn is_enter(input: &Input) -> bool {
    matches!(input, Input::Key { key } if key == "enter")
}

/// One input applied to `prompt`.
#[must_use]
pub fn prompt_input(prompt: &Prompt, input: &Input) -> PromptStep {
    let Input::Key { key } = input else {
        return PromptStep::Edit(prompt.clone());
    };

    match key.as_str() {
        "escape" | "ctrl-c" => PromptStep::Cancel,
        "enter" => PromptStep::Submit(prompt.clone()),
        "\u{7f}" | "\u{8}" => {
            let mut next = prompt.clone();

            next.text.pop();
            PromptStep::Edit(next)
        }
        typed if is_printable(typed) => {
            let mut next = prompt.clone();

            next.text.push_str(typed);
            PromptStep::Edit(next)
        }
        _ => PromptStep::Edit(prompt.clone()),
    }
}

/// The rest of one input chunk (one terminal read) applied to the open prompt.
///
/// A paste arrives as one chunk and the terminal turns its newlines into Enter, so an Enter with more keys after it in the
/// same chunk joins the lines with a space instead of submitting; only an Enter that ends the chunk submits. A submit or a
/// cancel consumes the whole chunk.
#[must_use]
pub fn prompt_chunk(prompt: &Prompt, inputs: &[Input]) -> PromptStep {
    let mut current = prompt.clone();

    for (at, input) in inputs.iter().enumerate() {
        if is_enter(input) {
            let more = inputs
                .iter()
                .skip(at.saturating_add(1))
                .any(|next| !is_enter(next));

            if !more {
                return PromptStep::Submit(current);
            }

            if !current.text.is_empty() && !current.text.ends_with(' ') {
                current.text.push(' ');
            }

            continue;
        }

        match prompt_input(&current, input) {
            PromptStep::Cancel => return PromptStep::Cancel,
            PromptStep::Edit(next) | PromptStep::Submit(next) => current = next,
        }
    }

    PromptStep::Edit(current)
}
