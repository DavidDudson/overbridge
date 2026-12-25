use ob_gui_api::{Key, Modifiers, Token, key_name};
use ob_proto::gui::{BindingRow, Bindings, WorkRow};

use crate::call::{ActionCall, binding_run_call};
use crate::fetch::Fetch;
use crate::key::{ViewKey, plain};
use crate::lines::{Span, ViewLine, error_line};
use crate::slot::Slot;

#[derive(Debug)]
struct Prompt {
    binding: BindingRow,
    row: WorkRow,
    text: String,
}

#[derive(Debug, Default)]
pub(crate) struct Bound {
    slot: Slot<Bindings>,
    prompt: Option<Prompt>,
    running: Option<String>,
    said: Option<Result<String, String>>,
}

impl Bound {
    pub(crate) fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        self.slot.refresh(fetch, &ViewKey::Bindings)
    }

    pub(crate) const fn prompting(&self) -> bool {
        self.prompt.is_some()
    }

    fn find(&self, name: &str) -> Option<&BindingRow> {
        self.slot
            .model()?
            .bindings
            .iter()
            .find(|binding| binding.key == name)
    }

    pub(crate) fn takes(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    pub(crate) fn press(&mut self, name: &str, row: Option<&WorkRow>) -> Option<ActionCall> {
        if self.running.is_some() {
            return None;
        }
        let binding = self.find(name)?.clone();
        let row = row?.clone();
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

    fn start(&mut self, binding: &BindingRow, row: &WorkRow, text: Option<&str>) -> ActionCall {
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

    pub(crate) fn lines(&self, taken: impl Fn(&str) -> bool, quiet: bool) -> Vec<ViewLine> {
        if let Some(prompt) = &self.prompt {
            let asked = prompt.binding.prompt.as_deref().unwrap_or_default();
            return vec![ViewLine {
                spans: vec![
                    Span::new(
                        format!("{} {} ", prompt.row.id, plain(asked)),
                        Token::InkMuted,
                    ),
                    Span::new(format!("{}▏", prompt.text), Token::Ink),
                    Span::new("  enter runs · esc cancels", Token::InkMuted),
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
        let spans: Vec<Span> = model
            .bindings
            .iter()
            .filter(|binding| !taken(&binding.key))
            .flat_map(|binding| {
                [
                    Span::new(format!("{} ", plain(&binding.key)), Token::Ink),
                    Span::new(format!("{}   ", plain(&binding.label)), Token::InkMuted),
                ]
            })
            .collect();
        let legend = (!spans.is_empty()).then_some(ViewLine {
            spans,
            selected: false,
        });

        legend
            .into_iter()
            .chain(self.status())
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
    fn a_binding_without_a_prompt_runs_on_the_press() {
        let call = loaded().press("T", Some(&row()));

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
                .lines(|_| false, false)
                .last()
                .map(|line| line.spans[0].text.clone())
        };

        assert!(bound.press("T", Some(&row())).is_some());
        assert_eq!(bound.press("T", Some(&row())), None);
        assert_eq!(last(&bound), Some("ticket sync running…".to_owned()));

        bound.ran(Ok("ticket sync: done".to_owned()));
        assert_eq!(last(&bound), Some("ticket sync: done".to_owned()));
        assert!(bound.press("T", Some(&row())).is_some());
    }

    #[test]
    fn a_prompt_takes_the_typing_until_enter_or_escape() {
        let typed = |keys: &[(&str, Option<&str>)]| {
            let mut bound = loaded();
            assert_eq!(bound.press("N", Some(&row())), None);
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
