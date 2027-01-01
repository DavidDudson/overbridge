//! Runs the chords `bindings.gui` adds. The server runs and sends; the window only matches the press.

use std::sync::Arc;

use gpui::{Context, KeyDownEvent, Keystroke, Window};
use ob_gui_views::{ActionCall, Chorded, ViewKey};

use super::Shell;
use crate::{actions, palette_model};

/// A press with Ctrl, Alt or Super, named as the config writes it, such as `ctrl-alt-g`.
pub(crate) fn chord_name(keystroke: &Keystroke) -> Option<String> {
    let held = keystroke.modifiers;
    if !(held.control || held.alt || held.platform) {
        return None;
    }
    let prefix: String = [
        (held.control, "ctrl-"),
        (held.alt, "alt-"),
        (held.shift, "shift-"),
        (held.platform, "super-"),
    ]
    .into_iter()
    .filter_map(|(down, name)| down.then_some(name))
    .collect();

    Some(format!("{prefix}{}", keystroke.key))
}

pub(super) fn binds(shell: &mut Shell, keystroke: &Keystroke) -> bool {
    chord_name(keystroke).is_some_and(|chord| shell.tabs.work().chord(&chord, None).is_some())
}

/// True when the config binds the chord.
pub(super) fn on_chord(
    shell: &mut Shell,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    if event.is_held {
        return binds(shell, &event.keystroke);
    }
    let ws = shell.controller.workspaces().focused().map(str::to_owned);
    let found = chord_name(&event.keystroke)
        .and_then(|chord| shell.tabs.work().chord(&chord, ws.as_deref()));
    match found {
        // A press names a built-in chord, which the config cannot bind, so this never loops.
        Some(Chorded::Press(chord)) => press(shell, &chord, window, cx),
        Some(Chorded::Call(call)) => post(shell, call, cx),
        None => return false,
    }

    true
}

// Unlike `Shell::replay`, the focus stays where it is, since some chords act on the focused side.
fn press(shell: &mut Shell, chord: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let Some(keystroke) = palette_model::keystroke(chord) else {
        return;
    };
    let event = KeyDownEvent {
        keystroke,
        is_held: false,
        prefer_character_input: false,
    };
    shell.leave_full_diff(&event);
    if !shell.on_pane_chord(&event, window, cx) {
        shell.on_tab_chord(&event, window, cx);
    }
}

fn post(shell: &Shell, call: ActionCall, cx: &Context<'_, Shell>) {
    let actions = Arc::clone(&shell.reach.tab_actions);
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { actions::run_off_thread(&actions, &call) })
            .await;
        this.update(cx, |shell, cx| {
            match result {
                Ok(said) => shell.reports.notice = Some(said),
                Err(why) => shell.report(why),
            }
            // A refusal can mean the config changed since the chords were read.
            shell.read_view(ViewKey::Bindings, cx);
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui::Keystroke;
    use pretty_assertions::assert_eq;

    use super::chord_name;

    #[test]
    fn a_press_is_named_as_the_config_writes_it() {
        let cases = [
            ("alt-g", Some("alt-g")),
            ("ctrl-alt-shift-g", Some("ctrl-alt-shift-g")),
            ("super-enter", Some("super-enter")),
            ("g", None),
            ("shift-g", None),
        ];
        for (press, expect) in cases {
            let keystroke = Keystroke::parse(press).expect("parses");

            assert_eq!(chord_name(&keystroke).as_deref(), expect, "{press}");
        }
    }
}
