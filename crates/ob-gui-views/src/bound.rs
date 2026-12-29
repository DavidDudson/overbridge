use ob_gui_api::{Key, Modifiers, Token, key_name};
use ob_proto::gui::{BindingRow, Bindings};

use crate::call::{ActionCall, Subject, binding_run_call, window_run_call};
use crate::fetch::Fetch;
use crate::key::{ViewKey, plain};
use crate::lines::{Span, ViewLine, error_line};
use crate::slot::Slot;

/// What a window chord from the config does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chorded {
    /// Press this one of the window's own chords.
    Press(String),
    /// Ask the server to run or send it.
    Call(ActionCall),
}

#[derive(Debug)]
struct Prompt {
    binding: BindingRow,
    row: Subject,
    text: String,
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) enum Listed {
    #[default]
    Tickets,
    Prs,
}

#[derive(Debug, Default)]
pub(crate) struct Bound {
    listed: Listed,
    slot: Slot<Bindings>,
    prompt: Option<Prompt>,
    running: Option<String>,
    said: Option<Result<String, String>>,
}

impl Bound {
    pub(crate) fn prs() -> Self {
        Self {
            listed: Listed::Prs,
            ..Self::default()
        }
    }

    pub(crate) fn fault(&self) -> Option<String> {
        self.slot.model()?.fault.as_deref().map(plain)
    }

    fn rows(&self) -> impl Iterator<Item = &BindingRow> {
        let listed = self.listed;
        self.slot
            .model()
            .into_iter()
            .flat_map(move |model| match listed {
                Listed::Tickets => &model.bindings,
                Listed::Prs => &model.prs,
            })
    }

    pub(crate) fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        self.slot.refresh(fetch, &ViewKey::Bindings)
    }

    pub(crate) fn cancel(&mut self) {
        self.prompt = None;
    }

    pub(crate) const fn prompting(&self) -> bool {
        self.prompt.is_some()
    }

    fn find(&self, name: &str) -> Option<&BindingRow> {
        self.rows().find(|binding| binding.key == name)
    }

    pub(crate) fn keys(&self) -> Vec<(String, String)> {
        self.rows()
            .map(|binding| (binding.key.clone(), plain(&binding.label)))
            .collect()
    }

    fn window(&self) -> impl Iterator<Item = &BindingRow> {
        self.slot
            .model()
            .into_iter()
            .flat_map(|model| &model.window)
    }

    pub(crate) fn window_keys(&self) -> Vec<(String, String)> {
        self.window()
            .map(|binding| (binding.key.clone(), plain(&binding.label)))
            .collect()
    }

    pub(crate) fn chord(&self, chord: &str, ws: Option<&str>) -> Option<Chorded> {
        let binding = self.window().find(|binding| binding.key == chord)?;

        Some(binding.press.as_ref().map_or_else(
            || Chorded::Call(window_run_call(binding, ws)),
            |press| Chorded::Press(press.clone()),
        ))
    }

    pub(crate) fn takes(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    pub(crate) fn press(&mut self, name: &str, row: Option<Subject>) -> Option<ActionCall> {
        if self.running.is_some() {
            return None;
        }
        let binding = self.find(name)?.clone();
        let row = row?;
        if binding.prompt.is_none() {
            return Some(self.start(&binding, &row, None));
        }
        self.prompt = Some(Prompt {
            binding,
            row,
            text: String::new(),
        });

        None
    }

    fn start(&mut self, binding: &BindingRow, row: &Subject, text: Option<&str>) -> ActionCall {
        self.running = Some(binding.label.clone());
        self.said = None;
        binding_run_call(binding, row, text)
    }

    pub(crate) fn ran(&mut self, result: Result<String, String>) {
        self.running = None;
        self.said = Some(result);
    }

    fn status(&self) -> Option<ViewLine> {
        if let Some(label) = &self.running {
            return Some(muted(format!("{} running…", plain(label))));
        }
        match self.said.as_ref()? {
            Ok(said) => Some(muted(plain(said))),
            Err(said) => Some(error_line(&plain(said))),
        }
    }

    pub(crate) fn typed(&mut self, key: &Key, typed: Option<&str>) -> Option<ActionCall> {
        let prompt = self.prompt.as_mut()?;
        let chord =
            key.modifiers.contains(Modifiers::CTRL) || key.modifiers.contains(Modifiers::ALT);
        match key_name(key).as_str() {
            "escape" => self.prompt = None,
            "backspace" => {
                prompt.text.pop();
            }
            "enter" => {
                let text = prompt.text.trim().to_owned();
                let done = self.prompt.take()?;
                return (!text.is_empty())
                    .then(|| self.start(&done.binding, &done.row, Some(&text)));
            }
            _other if !chord => {
                prompt.text.extend(
                    typed
                        .into_iter()
                        .flat_map(str::chars)
                        .filter(|ch| !ch.is_control()),
                );
            }
            _chord => {}
        }

        None
    }

    pub(crate) fn lines(&self, quiet: bool) -> Vec<ViewLine> {
        if let Some(prompt) = &self.prompt {
            let asked = prompt.binding.prompt.as_deref().unwrap_or_default();
            return vec![ViewLine {
                spans: vec![
                    Span::new(
                        format!("{} {} ", prompt.row.id, plain(asked)),
                        Token::InkMuted,
                    ),
                    Span::new(format!("{}▏", prompt.text), Token::Ink),
                ],
                selected: false,
            }];
        }
        let Some(model) = self.slot.model() else {
            return self
                .slot
                .error()
                .filter(|_| !quiet)
                .map(error_line)
                .into_iter()
                .collect();
        };
        self.status()
            .into_iter()
            .chain(
                model
                    .fault
                    .as_deref()
                    .map(|fault| error_line(&plain(fault))),
            )
            .collect()
    }
}

fn muted(text: String) -> ViewLine {
    ViewLine {
        spans: vec![Span::new(text, Token::InkMuted)],
        selected: false,
    }
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::WorkRow;

    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;
    use crate::fetch::FetchError;

    struct Served;

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(include_str!("../../../proto/fixtures/gui/gui-bindings.full.json").to_owned())
        }
    }

    fn row() -> WorkRow {
        serde_json::from_value(json!({
            "repo": "app", "id": "7", "title": "t", "url": "https://x/7", "status": "todo",
            "labels": [], "blockedBy": [], "updatedAt": ""
        }))
        .unwrap()
    }

    fn key(name: &str) -> Key {
        Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        }
    }

    fn args(call: ActionCall) -> Value {
        Value::Object(call.args)
    }

    fn loaded() -> Bound {
        let mut bound = Bound::default();
        bound.refresh(&Served);
        bound
    }

    #[test]
    fn a_window_chord_presses_or_runs_for_the_focused_workspace() {
        let bound = loaded();
        let call = |ws| match bound.chord("alt-g", ws) {
            Some(Chorded::Call(call)) => Some(args(call)),
            _other => None,
        };

        assert_eq!(
            call(Some("w1")),
            Some(json!({"key": "alt-g", "digest": "77aa10", "ws": "w1"}))
        );
        assert_eq!(
            call(None),
            Some(json!({"key": "alt-g", "digest": "77aa10"}))
        );
        assert_eq!(
            bound.chord("alt-j", None),
            Some(Chorded::Press("alt-p".to_owned()))
        );
        assert_eq!(bound.chord("alt-y", None), None);
    }

    #[test]
    fn a_binding_without_a_prompt_runs_on_the_press() {
        let call = loaded().press("T", Some(Subject::from(&row())));

        assert_eq!(
            call.map(args),
            Some(
                json!({"key": "T", "digest": "9d01be", "id": "7", "url": "https://x/7", "repo": "app"})
            )
        );
        assert_eq!(loaded().press("T", None), None);
    }

    #[test]
    fn a_second_press_waits_for_the_run_and_its_answer_is_shown() {
        let mut bound = loaded();
        let last = |bound: &Bound| {
            bound
                .lines(false)
                .last()
                .map(|line| line.spans[0].text.clone())
        };

        assert!(bound.press("T", Some(Subject::from(&row()))).is_some());
        assert_eq!(bound.press("T", Some(Subject::from(&row()))), None);
        assert_eq!(last(&bound), Some("ticket sync running…".to_owned()));

        bound.ran(Ok("ticket sync: done".to_owned()));
        assert_eq!(last(&bound), Some("ticket sync: done".to_owned()));
        assert!(bound.press("T", Some(Subject::from(&row()))).is_some());
    }

    #[test]
    fn a_prompt_takes_the_typing_until_enter_or_escape() {
        let typed = |keys: &[(&str, Option<&str>)]| {
            let mut bound = loaded();
            assert_eq!(bound.press("N", Some(Subject::from(&row()))), None);
            let calls: Vec<_> = keys
                .iter()
                .filter_map(|(name, text)| bound.typed(&key(name), *text).map(args))
                .collect();
            let text: Option<Value> = calls.first().map(|call| call["text"].clone());
            (bound.prompting(), text)
        };

        assert_eq!(
            typed(&[
                ("q", Some("q")),
                ("x", Some("x")),
                ("backspace", None),
                ("enter", None)
            ]),
            (false, Some(json!("q")))
        );
        assert_eq!(typed(&[("q", Some("q")), ("escape", None)]), (false, None));
        assert_eq!(typed(&[("enter", None)]), (false, None));
    }
}
