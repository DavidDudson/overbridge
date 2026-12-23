//! `Dialog`: confirms what cannot be undone, or collects a few fields. The title asks, the buttons answer it, and Escape
//! cancels. What can be undone takes a notice with Undo instead.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, FocusHandle, ParentElement as _, SharedString, Styled as _, Window, div,
    px,
};
use gpui_component::WindowExt as _;
use gpui_component::dialog::DialogEntrance;
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Theme, Token};

use super::{shadow, surface};
use crate::controls::button::{Button, Variant};
use crate::controls::paint;
use crate::fonts::Typeset as _;

const WIDTH: u16 = 440;

type Action = Rc<dyn Fn(&mut Window, &mut App)>;
type Body = Rc<dyn Fn() -> AnyElement>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    Cancel,
    Confirm,
}

/// The button the keyboard starts on: the safe one when confirming destroys.
const fn first_focus(destructive: bool) -> Choice {
    if destructive {
        Choice::Cancel
    } else {
        Choice::Confirm
    }
}

/// Closes the dialog, then does what the button answered.
fn choose(action: Option<&Action>, window: &mut Window, cx: &mut App) {
    window.close_dialog(cx);
    if let Some(action) = action {
        action(window, cx);
    }
}

/// Enter outside a button, such as in a field of the body: it never answers for a destructive dialog. The result
/// keeps the library from closing it a second time.
fn entered(destructive: bool, action: Option<&Action>, window: &mut Window, cx: &mut App) -> bool {
    if !destructive {
        choose(action, window, cx);
    }
    false
}

#[derive(Clone)]
pub(crate) struct Dialog {
    title: SharedString,
    message: SharedString,
    confirm: SharedString,
    cancel: SharedString,
    destructive: bool,
    width: u16,
    body: Option<Body>,
    other: Option<(SharedString, Action)>,
    on_confirm: Option<Action>,
}

impl Dialog {
    /// `message` says in one sentence what will be lost; `confirm` answers `title`.
    pub(crate) fn new(
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        confirm: impl Into<SharedString>,
    ) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            confirm: confirm.into(),
            cancel: SharedString::from("Cancel"),
            destructive: false,
            width: WIDTH,
            body: None,
            other: None,
            on_confirm: None,
        }
    }

    pub(crate) fn cancel(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel = label.into();
        self
    }

    pub(crate) const fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    pub(crate) const fn width(mut self, width: u16) -> Self {
        self.width = width;
        self
    }

    /// A block between the message and the buttons, such as fields or what would be lost.
    pub(crate) fn body(mut self, body: impl Fn() -> AnyElement + 'static) -> Self {
        self.body = Some(Rc::new(body));
        self
    }

    /// A further way out, at the left.
    pub(crate) fn other(
        mut self,
        label: impl Into<SharedString>,
        action: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.other = Some((label.into(), Rc::new(action)));
        self
    }

    pub(crate) fn on_confirm(mut self, action: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_confirm = Some(Rc::new(action));
        self
    }

    /// Opens it over the window, on the scrim.
    pub(crate) fn open(self, theme: &Theme, window: &mut Window, cx: &mut App) {
        let theme = theme.clone();
        let first = first_focus(self.destructive);
        let cancel = cx.focus_handle();
        let confirm = cx.focus_handle();
        let start = match first {
            Choice::Cancel => cancel.clone(),
            Choice::Confirm => confirm.clone(),
        };
        window.open_dialog(cx, move |dialog, window, _| {
            let content = self.content(&theme, Some((&cancel, &confirm)), window);
            let confirmed = self.on_confirm.clone();
            let destructive = self.destructive;
            surface(dialog, &theme, radius::POPUP)
                .shadow(shadow(&theme))
                .width(px(f32::from(self.width)))
                .entrance(DialogEntrance::None)
                .close_button(false)
                .p_0()
                .child(content)
                .on_ok(move |_, window, cx| entered(destructive, confirmed.as_ref(), window, cx))
        });
        // The dialog takes the focus as it opens, so the button takes it after.
        window.defer(cx, move |window, cx| start.focus(window, cx));
    }

    /// The card drawn in place, for the gallery: the ring is where the keyboard would start.
    pub(crate) fn card(&self, theme: &Theme, window: &Window) -> Div {
        surface(div(), theme, radius::POPUP)
            .flex_none()
            .w(px(f32::from(self.width)))
            .child(self.content(theme, None, window))
    }

    fn content(
        &self,
        theme: &Theme,
        handles: Option<(&FocusHandle, &FocusHandle)>,
        window: &Window,
    ) -> Div {
        let colour = |token| paint(theme, Some(token));
        let button = |choice: Choice, label: &SharedString| {
            let id = match choice {
                Choice::Cancel => "dialog-cancel",
                Choice::Confirm => "dialog-confirm",
            };
            let button = Button::new(id, label.clone(), theme);
            let button = match handles {
                Some((cancel, confirm)) => {
                    let handle = match choice {
                        Choice::Cancel => cancel,
                        Choice::Confirm => confirm,
                    };
                    button
                        .focus_handle(handle)
                        .show_focus(handle.is_focused(window))
                }
                None => button.show_focus(first_focus(self.destructive) == choice),
            };
            let action = match choice {
                Choice::Cancel => None,
                Choice::Confirm => self.on_confirm.clone(),
            };
            let button = match choice {
                Choice::Cancel => button,
                Choice::Confirm if self.destructive => button.variant(Variant::Danger),
                Choice::Confirm => button.variant(Variant::Primary),
            };
            button.on_click(move |_, window, cx| choose(action.as_ref(), window, cx))
        };
        let other = self.other.clone().map(|(label, action)| {
            Button::new("dialog-other", label, theme)
                .variant(Variant::Ghost)
                .on_click(move |_, window, cx| choose(Some(&action), window, cx))
        });
        let pad = px(f32::from(space::S16));
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(f32::from(space::S12)))
            .p(pad)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(f32::from(space::S8)))
                    .child(
                        div()
                            .typeset(text::TITLE)
                            .text_color(colour(Token::InkBright))
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .typeset(text::LABEL)
                            .text_color(colour(Token::Ink))
                            .child(self.message.clone()),
                    ),
            )
            .children(self.body.as_ref().map(|body| body()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(f32::from(space::S8)))
                    .children(other)
                    .child(div().flex_1())
                    .child(button(Choice::Cancel, &self.cancel))
                    .child(button(Choice::Confirm, &self.confirm)),
            )
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_keyboard_starts_on_the_safe_button_of_a_destructive_dialog() {
        for (destructive, choice) in [(true, Choice::Cancel), (false, Choice::Confirm)] {
            assert_eq!(first_focus(destructive), choice, "{destructive}");
        }
    }
}
