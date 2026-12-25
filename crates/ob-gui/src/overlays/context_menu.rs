//! `ContextMenu`: the actions of the thing that was right-clicked. A label ends with … when it opens a dialog, and
//! destructive entries come last in their own group.

use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, Context, DismissEvent, Div, ElementId, Entity, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels,
    Point, RenderOnce, SharedString, Styled as _, Subscription, Window, anchored, deferred, div,
    px,
};
use gpui_component::menu::{PopupMenu, PopupMenuItem};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use super::key_hint::KeyHint;
use super::surface;
use crate::controls::paint;
use crate::fonts::Typeset as _;

const WIDTH: f32 = 276.0;

type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub(crate) struct Item {
    label: SharedString,
    key: Option<SharedString>,
    reason: Option<SharedString>,
    destructive: bool,
    on_click: Option<OnClick>,
}

impl Item {
    pub(crate) fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            key: None,
            reason: None,
            destructive: false,
            on_click: None,
        }
    }

    pub(crate) fn key(mut self, key: &str) -> Self {
        self.key = Some(SharedString::from(key.to_owned()));
        self
    }

    /// Unavailable, and why. It stays in the menu so the others do not move.
    pub(crate) fn disabled(mut self, reason: impl Into<SharedString>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    pub(crate) const fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    pub(crate) fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

#[derive(Clone)]
pub(crate) enum Entry {
    /// A caption naming what the entries act on.
    Header(SharedString),
    Item(Item),
    Separator,
}

/// The token of an entry's label.
const fn ink(item: &Item) -> Token {
    match (item.reason.is_some(), item.destructive) {
        (true, _) => Token::InkMuted,
        (false, true) => Token::StatusFailed,
        (false, false) => Token::InkBright,
    }
}

fn row(item: &Item, theme: &Theme) -> Div {
    let colour = ink(item);
    div()
        .flex()
        .w_full()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .h(px(f32::from(size::ROW)))
        .typeset(text::LABEL)
        .text_color(paint(theme, Some(colour)))
        .child(item.label.clone())
        .children(item.reason.clone().map(|reason| {
            div()
                .typeset(text::CAPTION)
                .text_color(paint(theme, Some(Token::InkMuted)))
                .child(reason)
        }))
        .children(
            item.key
                .as_ref()
                .map(|key| div().ml_auto().child(KeyHint::new(key, theme))),
        )
}

fn run(handler: Option<&OnClick>, window: &mut Window, cx: &mut App) {
    if let Some(handler) = handler {
        handler(window, cx);
    }
}

/// The library's entry drawing [`row`].
fn entry(item: Item, theme: Theme) -> PopupMenuItem {
    let disabled = item.reason.is_some();
    let on_click = item.on_click.clone();
    let spoken = item.reason.as_ref().map_or_else(
        || item.label.clone(),
        |reason| SharedString::from(format!("{}, {reason}", item.label)),
    );
    PopupMenuItem::element(move |_, _| row(&item, &theme))
        .accessibility_label(spoken)
        .disabled(disabled)
        .on_click(move |_, window, cx| {
            run(on_click.as_ref(), window, cx);
        })
}

/// `back` is what takes the keyboard again once the menu closes.
fn build(
    entries: &[Entry],
    theme: &Theme,
    back: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<PopupMenu> {
    let entries = entries.to_vec();
    let theme = theme.clone();
    PopupMenu::build(window, cx, move |menu, _, _| {
        let menu = menu.min_w(px(WIDTH)).max_w(px(WIDTH));
        let menu = match back {
            Some(handle) => menu.action_context(handle),
            None => menu,
        };
        entries.into_iter().fold(menu, |menu, next| match next {
            Entry::Header(label) => menu.label(label),
            Entry::Separator => menu.separator(),
            Entry::Item(item) => menu.item(entry(item, theme.clone())),
        })
    })
}

/// The library's menu on the overlay surface, which clips the shadow the library gives it.
fn framed(menu: Entity<PopupMenu>, theme: &Theme) -> Div {
    surface(div(), theme, radius::POPUP)
        .flex_none()
        .overflow_hidden()
        .child(menu)
}

/// The menu drawn in place, for the gallery.
#[derive(IntoElement)]
pub(crate) struct OpenMenu {
    id: &'static str,
    entries: Vec<Entry>,
    theme: Theme,
}

impl OpenMenu {
    pub(crate) fn new(id: &'static str, entries: Vec<Entry>, theme: &Theme) -> Self {
        Self {
            id,
            entries,
            theme: theme.clone(),
        }
    }
}

impl RenderOnce for OpenMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // The rows keep the colours they were built with, so another theme takes another menu.
        let deck = self.theme.color(Token::Deck).hex();
        let id = ElementId::NamedInteger(self.id.into(), u64::from(deck));
        let menu = window.use_keyed_state(id, cx, |window, cx| {
            build(&self.entries, &self.theme, None, window, cx)
        });
        framed(menu.read(cx).clone(), &self.theme)
    }
}

struct Open {
    at: Point<Pixels>,
    menu: Entity<PopupMenu>,
    _dismissed: Subscription,
}

fn close(state: &Entity<Option<Open>>, cx: &mut App) {
    state.update(cx, |open, cx| {
        *open = None;
        cx.notify();
    });
}

pub(crate) struct Dropped {
    menu: Entity<PopupMenu>,
    _closing: [Subscription; 2],
}

impl Dropped {
    pub(crate) fn open<T: 'static>(
        entries: &[Entry],
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<'_, T>,
        closed: fn(&mut T, &mut Context<'_, T>),
    ) -> Self {
        let back = window.focused(cx);
        let menu = build(entries, theme, back, window, cx);
        let handle = menu.focus_handle(cx);
        handle.focus(window, cx);
        let dismissed = cx.subscribe(&menu, move |owner, _, _: &DismissEvent, cx| {
            closed(owner, cx);
        });
        let blurred = cx.on_blur(&handle, window, move |owner, _, cx| closed(owner, cx));

        Self {
            menu,
            _closing: [dismissed, blurred],
        }
    }

    pub(crate) fn hanging(&self, theme: &Theme) -> impl IntoElement + use<> {
        let menu = framed(self.menu.clone(), theme);
        let below = anchored().anchor(Anchor::TopRight).snap_to_window();
        div().size_0().child(deferred(below.child(menu)))
    }
}

/// `target`, which opens the menu under the pointer on a right click.
#[derive(IntoElement)]
pub(crate) struct ContextMenu {
    id: ElementId,
    target: AnyElement,
    entries: Vec<Entry>,
    theme: Theme,
}

impl ContextMenu {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        target: impl IntoElement,
        entries: Vec<Entry>,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            target: target.into_any_element(),
            entries,
            theme: theme.clone(),
        }
    }
}

impl RenderOnce for ContextMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| None::<Open>);
        let open = state
            .read(cx)
            .as_ref()
            .map(|open| (open.at, open.menu.clone()));
        let popup = open.map(|(at, menu)| {
            let menu = framed(menu, &self.theme);
            deferred(anchored().position(at).snap_to_window().child(menu))
        });
        let Self {
            id,
            target,
            entries,
            theme,
        } = self;
        div()
            .id(id)
            .flex_none()
            .child(target)
            .children(popup)
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                let back = window.focused(cx);
                let menu = build(&entries, &theme, back, window, cx);
                menu.focus_handle(cx).focus(window, cx);
                let closing = state.clone();
                let dismissed = window.subscribe(&menu, cx, move |_, _: &DismissEvent, _, cx| {
                    close(&closing, cx);
                });
                state.update(cx, |open, cx| {
                    *open = Some(Open {
                        at: event.position,
                        menu,
                        _dismissed: dismissed,
                    });
                    cx.notify();
                });
            })
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_disabled_entry_is_muted_even_when_it_destroys() {
        let plain = || Item::new("Open");
        let cases = [
            (plain(), Token::InkBright),
            (plain().destructive(), Token::StatusFailed),
            (plain().disabled("not frozen"), Token::InkMuted),
            (
                plain().destructive().disabled("not frozen"),
                Token::InkMuted,
            ),
        ];

        for (item, expected) in cases {
            assert_eq!(
                ink(&item),
                expected,
                "{} {}",
                item.destructive,
                item.reason.is_some()
            );
        }
    }
}
