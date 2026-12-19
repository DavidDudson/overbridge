//! A one-line text prompt (`src/prompt.ts`): each pane draws it in its own footer.

use ob_pane::Input;

/// What the user has typed, and which binding and row asked for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    /// The key whose binding asked for the text.
    pub binding: String,
    /// The question it asked.
    pub label: String,
    /// The row it was asked on, so a list that moves while the user types never sends the text to another row.
    pub row: String,
}

/// What an input chunk did to the open prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptStep {
    Edit(Prompt),
    Cancel,
    Submit(Prompt),
}

fn printable(key: &str) -> bool {
    let mut letters = key.chars();

    matches!((letters.next(), letters.next()), (Some(letter), None) if letter >= ' ' && letter != '\u{7f}')
}

fn edit(prompt: &Prompt, input: &Input) -> PromptStep {
    let Input::Key(key) = input else {
        return PromptStep::Edit(prompt.clone());
    };
    let mut next = prompt.clone();

    match key.as_str() {
        "escape" | "ctrl-c" => return PromptStep::Cancel,
        "enter" => return PromptStep::Submit(next),
        "\u{7f}" | "\u{8}" => {
            next.text.pop();
        }
        typed if printable(typed) => next.text.push_str(typed),
        _ => {}
    }

    PromptStep::Edit(next)
}

fn is_enter(input: &Input) -> bool {
    matches!(input, Input::Key(key) if key == "enter")
}

/// The rest of one input chunk applied to the open prompt.
///
/// A paste arrives as one chunk whose newlines are Enter, so an Enter with more keys after it joins the lines with a space;
/// only an Enter that ends the chunk submits.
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

            if !(current.text.is_empty() || current.text.ends_with(' ')) {
                current.text.push(' ');
            }
            continue;
        }

        match edit(&current, input) {
            PromptStep::Cancel => return PromptStep::Cancel,
            PromptStep::Edit(next) | PromptStep::Submit(next) => current = next,
        }
    }

    PromptStep::Edit(current)
}

/// The prompt as one footer line: its question, the typed text and a cursor.
#[must_use]
pub fn prompt_line(label: &str, prompt: &Prompt) -> String {
    format!("{label}{}█", prompt.text)
}
