//! The diff panel obd opens over the diff: what a read, a key and the countdown do to it, and how
//! it draws. It reads no other state: the facts come in as arguments and what the shell must do goes
//! out as effects (`panel_glue.rs`).

use std::rc::Rc;
use std::time::Instant;

use gpui::{AnyElement, ClipboardItem, Context, Div, div, px, rgb};
use gpui::{InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _};
use ob_action::Action;
use ob_gui_api::control_ids::DIFF_PANEL_CLOSE;
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Key, KeyOutcome, Modifiers, Pane as _, Theme, Token};
use ob_gui_diff_gpui::{Command, DiffPane, Effect as PaneEffect, Mode, OnPick, Pick, RowMenu};
use ob_proto::gui::DiffPanel;

use super::{Shell, diff_open, layout_switch, panel_glue};
use crate::context_ring::ContextRing;
use crate::controls::button::{Button, Variant};
use crate::controls::view_header::{Control, ViewHeader, button_width};
use crate::fonts::Typeset as _;
use crate::overlays::context_menu::{Entry, Item};
use crate::panel::{Change, IDLE, Keyboard, Open, Panel};

/// Where the window's keyboard is.
#[derive(Debug, Clone, Copy)]
pub(super) struct Facts<'a> {
    pub(super) focused: Option<&'a str>,
    /// A list beside the pane or the top row has the keyboard.
    pub(super) elsewhere: bool,
}

/// What a read is applied against.
#[derive(Clone, Copy)]
pub(super) struct At<'a> {
    pub(super) facts: Facts<'a>,
    pub(super) theme: &'a Theme,
    pub(super) now: Instant,
}

/// What the panel's header draws from.
pub(super) struct View<'a> {
    pub(super) open: &'a Open,
    pub(super) theme: &'a Theme,
    pub(super) width: f32,
}

/// What the shell does for the panel.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    /// Starts the countdown.
    Tick,
    Send {
        action: Action,
        ws: String,
        seq: u64,
    },
    /// The panel left `ws`, whose diff was held under it.
    Gone(String),
    Failed {
        ws: String,
        message: String,
    },
}

/// True when the read changed what is drawn.
pub(super) fn apply(
    panel: &mut Panel,
    ws: &str,
    read: &DiffPanel,
    at: At<'_>,
) -> (bool, Vec<Effect>) {
    let At { facts, theme, now } = at;
    match panel.state.apply(ws, read, now) {
        Change::None => (false, Vec::new()),
        Change::Reread => (panel.fill(read, theme), Vec::new()),
        Change::Opened => {
            panel.pane = None;
            panel.fill(read, theme);
            panel.keyboard = Some(Keyboard::Take);
            (true, vec![Effect::Tick])
        }
        Change::Retargeted => {
            panel.pane = None;
            panel.fill(read, theme);
            (true, Vec::new())
        }
        Change::Closed(open) => (true, vec![gone(panel, open.ws, facts)]),
    }
}

fn gone(panel: &mut Panel, ws: String, facts: Facts<'_>) -> Effect {
    panel.clear();
    let here = facts.focused == Some(ws.as_str());
    panel.keyboard = (here && !facts.elsewhere).then_some(Keyboard::Return);

    Effect::Gone(ws)
}

pub(super) fn close(panel: &mut Panel, facts: Facts<'_>) -> Vec<Effect> {
    let Some(open) = panel.state.dismiss() else {
        return Vec::new();
    };
    let send = Effect::Send {
        action: Action::DiffPanelClose,
        ws: open.ws.clone(),
        seq: open.seq,
    };

    // cleared first, so a send that fails at once brings the panel back
    vec![gone(panel, open.ws, facts), send]
}

pub(super) fn tick(panel: &mut Panel, facts: Facts<'_>, now: Instant) -> Option<Effect> {
    if panel.state.expired(now) {
        let open = panel.state.dismiss()?;
        return Some(gone(panel, open.ws, facts));
    }

    panel.state.due_touch(now).map(|(ws, seq)| Effect::Send {
        action: Action::DiffPanelTouch,
        ws,
        seq,
    })
}

/// A refused close brings the panel back as it was last read.
pub(super) fn failed(
    panel: &mut Panel,
    ws: String,
    seq: u64,
    message: String,
    at: At<'_>,
) -> Vec<Effect> {
    panel.state.restore(&ws, seq);
    let hidden = panel.state.current().is_none();
    let mut effects = match panel.last.clone() {
        Some(last) if hidden && last.seq == seq => apply(panel, &ws, &last, at).1,
        _ => Vec::new(),
    };
    effects.push(Effect::Failed { ws, message });

    effects
}

/// What a key does with the panel on screen, and whether it used it. `None` when none is.
pub(super) fn key(
    panel: &mut Panel,
    key: &Key,
    facts: Facts<'_>,
    now: Instant,
) -> Option<(bool, Vec<Effect>)> {
    if facts.elsewhere || panel.state.open(facts.focused?).is_none() {
        return None;
    }
    if matches!(key.name.as_str(), "escape" | "q") && key.modifiers == Modifiers::NONE {
        return Some((true, close(panel, facts)));
    }
    let used = panel.pane.as_mut()?.key(key) == KeyOutcome::Consumed;
    if used {
        panel.state.touch(now);
    }

    Some((used, Vec::new()))
}

/// The pane fitted to its room, as drawn.
pub(super) fn body(
    panel: &mut Panel,
    narrow: bool,
    picked: Option<Mode>,
    (on_pick, menu): (&OnPick, &RowMenu),
) -> Option<(Mode, AnyElement)> {
    let pane = panel.pane.as_mut()?;
    pane.fit_mode(narrow, picked);
    let mode = pane.state().mode();

    Some((mode, pane.view_opening(on_pick, menu)))
}

pub(super) fn area(
    panel: &Panel,
    view: &View<'_>,
    (mode, body): (Mode, AnyElement),
    menu: impl FnOnce(Vec<Entry>) -> AnyElement,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let header = header(panel, view, mode, menu, cx);
    let View { open, theme, .. } = *view;
    let muted = rgb(theme.color(Token::InkMuted).hex());
    let note = open.note.clone().map(|note| {
        div()
            .px(px(f32::from(space::S8)))
            .text_color(muted)
            .child(note)
    });

    div()
        .size_full()
        .flex()
        .flex_col()
        .debug_selector(|| "diff-panel".to_owned())
        .capture_any_mouse_down(cx.listener(|shell, _, _, _| panel_glue::touch(shell)))
        .on_scroll(cx.listener(|shell, _, _, _| panel_glue::touch(shell)))
        .child(header)
        .children(note)
        .child(div().flex_1().min_h(px(0.0)).child(body))
        .into_any_element()
}

/// The layout picked in the pane, for the shell to keep.
pub(super) fn copy_from(pane: &mut DiffPane, cx: &Context<'_, Shell>) -> Option<Mode> {
    pane.take_effects()
        .into_iter()
        .fold(None, |picked, effect| {
            match effect {
                PaneEffect::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                PaneEffect::Layout(mode) => return Some(mode),
                PaneEffect::None
                | PaneEffect::Patch { .. }
                | PaneEffect::Scope(_)
                | PaneEffect::Send { .. }
                | PaneEffect::Turn(_)
                | PaneEffect::Follow
                | PaneEffect::Reload
                | PaneEffect::FullDiff
                | PaneEffect::ThreadReply { .. }
                | PaneEffect::ThreadResolve { .. }
                | PaneEffect::PendingSave { .. }
                | PaneEffect::PendingDiscard { .. }
                | PaneEffect::PendingSubmit { .. }
                | PaneEffect::Edit { .. }
                | PaneEffect::Viewed { .. } => {}
            }
            picked
        })
}

pub(super) fn on_pick(cx: &Context<'_, Shell>) -> OnPick {
    let picker = cx.weak_entity();
    Rc::new(move |pick, window, cx| {
        picker
            .update(cx, |shell, cx| {
                if let Pick::Open { file, line, target } = pick {
                    let asked = diff_open::Asked { file, line, target };
                    diff_open::from_panel(shell, asked, window, cx);
                } else {
                    panel_glue::pick(shell, pick, cx);
                }
            })
            .unwrap_or_default();
    })
}

fn header(
    panel: &Panel,
    view: &View<'_>,
    mode: Mode,
    menu: impl FnOnce(Vec<Entry>) -> AnyElement,
    cx: &Context<'_, Shell>,
) -> Div {
    let View { open, theme, width } = *view;
    let entries = layout_switch::LAYOUTS
        .iter()
        .zip(layout_switch::LAYOUT_CONTROLS)
        .map(|(&(listed, _, name), control)| {
            let picker = on_pick(cx);
            let item = Item::new(name).checked(listed == mode);
            Entry::Item(item.on_press(control, move |window, cx| {
                picker(Pick::Command(Command::Layout(listed)), window, cx);
            }))
        })
        .collect();
    let picker = on_pick(cx);
    let layout =
        layout_switch::control("diff-panel-layout", mode, theme, move |pick, window, cx| {
            picker(pick, window, cx);
        });
    let layout = Control {
        width: f32::from(size::CONTROL_BAR * 4),
        inline: layout.into_any_element(),
        entries,
    };
    let left = panel.state.left(Instant::now());
    let seconds = (left * IDLE.as_secs_f32()).ceil();
    let closes = format!("Closes in {seconds}s");
    let countdown = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .text_color(rgb(theme.color(Token::InkMuted).hex()))
        .child(ContextRing::share(theme, left, Token::Focus))
        .child(closes.clone());
    let weak = cx.weak_entity();
    let close = Button::new("diff-panel-close", "Close", theme)
        .in_bar()
        .variant(Variant::Ghost)
        .on_press(DIFF_PANEL_CLOSE, move |_, _, cx| {
            weak.update(cx, |shell, cx| {
                panel_glue::close_panel(shell, cx);
                cx.notify();
            })
            .unwrap_or_default();
        });
    let counts = format!("+{} \u{2212}{}", open.added, open.removed);
    let header = ViewHeader {
        controls: vec![layout],
        hint: Some(open.title.clone()),
        keep_hint: true,
        end: vec![
            (
                button_width(&counts),
                div()
                    .text_color(rgb(theme.color(Token::InkMuted).hex()))
                    .child(counts.clone())
                    .into_any_element(),
            ),
            (
                button_width(&closes) + f32::from(size::ICON),
                countdown.into_any_element(),
            ),
            (button_width("Close"), close.into_any_element()),
        ],
        ..ViewHeader::default()
    };

    header.draw(theme, width, menu).typeset(text::LABEL)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pretty_assertions::assert_eq;

    use super::*;

    const HERE: Facts<'_> = Facts {
        focused: Some("work"),
        elsewhere: false,
    };

    fn at(theme: &Theme, now: Instant) -> At<'_> {
        At {
            facts: HERE,
            theme,
            now,
        }
    }

    fn opened(now: Instant) -> (Panel, Vec<Effect>) {
        let mut panel = Panel::default();
        let read = DiffPanel {
            seq: 3,
            open: true,
            ..DiffPanel::default()
        };
        let theme = Theme::darcula();
        let (_, effects) = apply(&mut panel, "work", &read, at(&theme, now));

        (panel, effects)
    }

    fn send(action: Action) -> Effect {
        Effect::Send {
            action,
            ws: "work".to_owned(),
            seq: 3,
        }
    }

    #[test]
    fn closing_lets_the_diff_go_and_tells_obd() {
        let (mut panel, effects) = opened(Instant::now());
        assert_eq!(effects, [Effect::Tick]);

        let effects = close(&mut panel, HERE);

        assert_eq!(
            effects,
            [
                Effect::Gone("work".to_owned()),
                send(Action::DiffPanelClose)
            ]
        );
        assert_eq!(panel.keyboard, Some(Keyboard::Return));
    }

    #[test]
    fn an_idle_panel_hides_without_closing_it_on_obd() {
        let start = Instant::now();
        let (mut panel, _) = opened(start);
        let later = start
            .checked_add(IDLE + Duration::from_secs(1))
            .expect("in range");

        let effect = tick(&mut panel, HERE, later);

        assert_eq!(effect, Some(Effect::Gone("work".to_owned())));
    }

    #[test]
    fn a_refused_close_brings_the_panel_back_with_the_reason() {
        let now = Instant::now();
        let (mut panel, _) = opened(now);
        close(&mut panel, HERE);

        let effects = failed(
            &mut panel,
            "work".to_owned(),
            3,
            "no".to_owned(),
            at(&Theme::darcula(), now),
        );

        assert_eq!(
            effects,
            [
                Effect::Tick,
                Effect::Failed {
                    ws: "work".to_owned(),
                    message: "no".to_owned()
                }
            ]
        );
        assert!(panel.state.open("work").is_some());
    }
}
