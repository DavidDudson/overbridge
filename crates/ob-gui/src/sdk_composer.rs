//! The message box under a workspace's SDK view: send or queue, stop, and the permission mode.
//! obd holds the queue; this only asks.

use gpui::{
    App, Context, Entity, Focusable as _, IntoElement, RenderOnce, SharedString, WeakEntity, Window,
};
use gpui_component::IndexPath;
use gpui_component::input::{InputEvent, TextareaState};
use gpui_component::select::{SearchableVec, SelectEvent};
use ob_gui_api::Theme;
use ob_gui_api::control_ids::COMPOSER_PERMISSION;
use serde_json::{Value, json};

use super::Shell;
use crate::controls::select::{self, Select};
use crate::orchestrator_thread::clean;
use crate::thread::composer::{Composer, ComposerAction, Picker};

/// Claude's mode names and the words for them.
const MODES: [(&str, &str); 3] = [
    ("default", "Ask before edits"),
    ("acceptEdits", "Edit freely"),
    ("plan", "Plan first"),
];

/// What a pane keeps between frames: the draft and the mode select.
#[derive(Clone)]
pub(super) struct Inputs {
    draft: Entity<TextareaState>,
    mode: Entity<select::State>,
}

pub(super) fn typing(inputs: &Inputs, window: &Window, cx: &App) -> bool {
    inputs.draft.focus_handle(cx).is_focused(window)
}

fn options() -> Vec<SharedString> {
    MODES.iter().map(|&(_, label)| label.into()).collect()
}

/// The command a press asks of the session.
fn command(action: ComposerAction, draft: &str) -> Option<Value> {
    match action {
        ComposerAction::Send => {
            (!draft.trim().is_empty()).then(|| json!({"type": "send", "text": draft}))
        }
        ComposerAction::Stop => Some(json!({"type": "interrupt"})),
        ComposerAction::SendNow => Some(json!({"type": "send-now"})),
        ComposerAction::Unqueue => Some(json!({"type": "unqueue"})),
        ComposerAction::Attach => None,
    }
}

fn mode_command(label: &str) -> Option<Value> {
    MODES
        .iter()
        .find(|(_, words)| *words == label)
        .map(|(mode, _)| json!({"type": "set-permission-mode", "mode": mode}))
}

/// The oldest queued message, and how many wait behind it.
fn next_row(queued: &[String]) -> Option<String> {
    let first = clean(queued.first()?);

    Some(match queued.len().saturating_sub(1) {
        0 => first,
        more => format!("{first}  +{more}"),
    })
}

/// A refused message goes back above whatever was typed since.
fn restored(refused: String, newer: &str) -> String {
    if newer.is_empty() {
        return refused;
    }

    format!("{refused}\n{newer}")
}

/// Sends what `draft` holds; the text comes back if obd does not take it.
fn submit(
    shell: &mut Shell,
    ws: &str,
    (action, draft): (ComposerAction, &Entity<TextareaState>),
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let text = draft.read(cx).value().to_string();
    let Some(body) = command(action, &text) else {
        return;
    };
    let Some(asked) = super::post_command(shell, ws, &body, cx) else {
        return;
    };
    let sends = action == ComposerAction::Send;
    if sends {
        draft.update(cx, |draft, cx| draft.set_value("", window, cx));
    }
    let (draft, ws) = (draft.clone(), ws.to_owned());
    cx.spawn_in(window, async move |this, cx| {
        let Err(why) = asked.await else { return };
        this.update_in(cx, |shell, window, cx| {
            shell.report(format!("{ws}: {why}"));
            if sends {
                let words = restored(text, &draft.read(cx).value());
                draft.update(cx, |draft, cx| draft.set_value(words, window, cx));
            }
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

fn made(ws: &str, shell: &WeakEntity<Shell>, window: &mut Window, cx: &mut App) -> Inputs {
    let draft = Composer::input(window, cx);
    let mode = Select::state(COMPOSER_PERMISSION, &options(), 0, window, cx);
    let (entered, owner) = (shell.clone(), ws.to_owned());
    window
        .subscribe(&draft, cx, move |draft, event: &InputEvent, window, cx| {
            if !matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                return;
            }
            let _gone = entered.update(cx, |shell, cx| {
                submit(shell, &owner, (ComposerAction::Send, &draft), window, cx);
            });
        })
        .detach();
    let (picked, owner) = (shell.clone(), ws.to_owned());
    window
        .subscribe(
            &mode,
            cx,
            move |_, event: &SelectEvent<SearchableVec<SharedString>>, _, cx| {
                let SelectEvent::Confirm(Some(label)) = event else {
                    return;
                };
                let Some(body) = mode_command(label) else {
                    return;
                };
                let _gone = picked.update(cx, |shell, cx| {
                    super::tell(shell, &owner, &body, cx);
                });
            },
        )
        .detach();

    Inputs { draft, mode }
}

#[derive(IntoElement)]
pub(super) struct Dock {
    pub(super) ws: String,
    pub(super) shell: WeakEntity<Shell>,
    pub(super) theme: Theme,
    pub(super) inputs: Option<Inputs>,
    pub(super) queued: Vec<String>,
    pub(super) turning: bool,
    /// The session's mode, once it has said one.
    pub(super) mode: Option<String>,
    /// Refusals so far; a new one puts the session's mode back on the select.
    pub(super) failures: usize,
}

impl RenderOnce for Dock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let inputs = self.inputs.unwrap_or_else(|| {
            let inputs = made(&self.ws, &self.shell, window, cx);
            let _gone = self.shell.update(cx, |shell, _| {
                shell.sdk.keep(&self.ws, inputs.clone());
            });
            inputs
        });
        // the session's word wins over the last pick; a mode not offered shows none
        let said =
            window.use_keyed_state(("sdk-mode", inputs.mode.entity_id()), cx, |_, _| (None, 0));
        let now = (self.mode, self.failures);
        if *said.read(cx) != now {
            let row = MODES
                .iter()
                .position(|&(mode, _)| Some(mode) == now.0.as_deref())
                .map(|row| IndexPath::default().row(row));
            inputs
                .mode
                .update(cx, |state, cx| state.set_selected_index(row, window, cx));
            said.update(cx, |said, _| *said = now);
        }
        let permission = Picker {
            state: inputs.mode.clone(),
            options: options(),
        };
        let (shell, ws, draft) = (self.shell, self.ws, inputs.draft.clone());
        let composer = Composer::new("sdk-composer", &inputs.draft, permission, &self.theme)
            .running(self.turning)
            .on_action(move |action, window, cx| {
                let _gone = shell.update(cx, |shell, cx| {
                    submit(shell, &ws, (action, &draft), window, cx);
                });
            });

        match next_row(&self.queued) {
            Some(message) => composer.queued(message),
            None => composer,
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_refused_message_comes_back_without_losing_a_newer_draft() {
        let cases = [("", "sent"), ("typing", "sent\ntyping")];
        for (newer, want) in cases {
            assert_eq!(restored("sent".to_owned(), newer), want, "{newer}");
        }
    }

    #[test]
    fn each_press_asks_its_command_and_a_blank_draft_asks_nothing() {
        let cases = [
            (
                (ComposerAction::Send, "hi"),
                Some(json!({"type": "send", "text": "hi"})),
            ),
            ((ComposerAction::Send, " \n"), None),
            (
                (ComposerAction::Stop, ""),
                Some(json!({"type": "interrupt"})),
            ),
            (
                (ComposerAction::SendNow, ""),
                Some(json!({"type": "send-now"})),
            ),
            (
                (ComposerAction::Unqueue, ""),
                Some(json!({"type": "unqueue"})),
            ),
            ((ComposerAction::Attach, "hi"), None),
        ];
        for ((action, draft), want) in cases {
            assert_eq!(command(action, draft), want, "{action:?} {draft:?}");
        }
    }

    #[test]
    fn a_mode_pick_asks_for_claudes_name_of_it() {
        assert_eq!(
            ["Edit freely", "Ask before edits", "Plan first"]
                .map(|label| mode_command(label).map(|body| body["mode"].clone())),
            [
                Some(json!("acceptEdits")),
                Some(json!("default")),
                Some(json!("plan"))
            ]
        );
    }

    #[test]
    fn the_queued_row_shows_the_oldest_and_counts_the_rest() {
        let queued = ["a\u{1b}".to_owned(), "b".to_owned(), "c".to_owned()];

        assert_eq!(
            (next_row(&queued), next_row(&queued[..1]), next_row(&[])),
            (Some("a  +2".to_owned()), Some("a".to_owned()), None)
        );
    }
}
