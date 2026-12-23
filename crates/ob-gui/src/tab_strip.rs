//! `TabStrip`: what is open in one place, one tab active. The underline is `Focus` while the strip has the keyboard.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    ScrollHandle, SharedString, Styled, Window, div, px, svg,
};
use gpui_component::tab::{Tab, TabBar};
use gpui_component::{Icon, Sizable as _, Size};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use crate::agent_status::AgentState;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;

type OnTab = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The drawing before a tab's title.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Leading {
    Icon(Lucide),
    Status(AgentState),
}

pub(crate) struct TabItem {
    title: SharedString,
    leading: Option<Leading>,
    badge: Option<u32>,
    hint: Option<SharedString>,
    closable: bool,
}

impl TabItem {
    pub(crate) fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            leading: None,
            badge: None,
            hint: None,
            closable: false,
        }
    }

    pub(crate) const fn leading(mut self, leading: Leading) -> Self {
        self.leading = Some(leading);
        self
    }

    /// A count that wants attention.
    pub(crate) const fn badge(mut self, count: u32) -> Self {
        self.badge = Some(count);
        self
    }

    /// The key that opens the tab.
    pub(crate) fn hint(mut self, key: impl Into<SharedString>) -> Self {
        self.hint = Some(key.into());
        self
    }

    pub(crate) const fn closable(mut self) -> Self {
        self.closable = true;
        self
    }
}

/// When a tab's close button is drawn. Its space is kept, so no tab moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Close {
    None,
    Shown,
    OnHover,
}

const fn close(closable: bool, index: usize, active: usize) -> Close {
    match (closable, index == active) {
        (false, _) => Close::None,
        (true, true) => Close::Shown,
        (true, false) => Close::OnHover,
    }
}

const fn underline(keyboard: bool) -> Token {
    if keyboard { Token::Focus } else { Token::Line }
}

#[derive(IntoElement)]
pub(crate) struct TabStrip {
    id: SharedString,
    items: Vec<TabItem>,
    active: usize,
    theme: Theme,
    keyboard: bool,
    size: Size,
    on_select: Option<OnTab>,
    on_close: Option<OnTab>,
}

impl TabStrip {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        items: Vec<TabItem>,
        active: usize,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            items,
            active,
            theme: theme.clone(),
            keyboard: false,
            size: Size::Medium,
            on_select: None,
            on_close: None,
        }
    }

    /// Whether what the strip shows holds the keyboard.
    pub(crate) const fn keyboard(mut self, keyboard: bool) -> Self {
        self.keyboard = keyboard;
        self
    }

    /// As tall as the title bar.
    pub(crate) const fn tall(mut self) -> Self {
        self.size = Size::Large;
        self
    }

    pub(crate) fn on_select(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    pub(crate) fn on_close(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for TabStrip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let title = self.items.get(self.active).map(|item| item.title.clone());
        let shown = (self.active, title, window.viewport_size().width);
        let scroll = scroll_to(&self.id, shown, window, cx);
        let tabs: Vec<Tab> = self
            .items
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let draw = Draw {
                    theme: &self.theme,
                    group: SharedString::from(format!("{}-{index}", self.id)),
                    index,
                    active: self.active,
                    keyboard: self.keyboard,
                    large: self.size == Size::Large,
                };
                draw.tab(item, self.on_close.clone())
            })
            .collect();
        let bar = TabBar::new(self.id)
            .with_size(self.size)
            .track_scroll(&scroll)
            .selected_index(self.active)
            .children(tabs);
        match self.on_select {
            Some(handler) => bar.on_click(move |index, window, cx| handler(*index, window, cx)),
            None => bar,
        }
    }
}

/// What the active tab was last revealed for: its place, its title and the window's width.
type Shown = (usize, Option<SharedString>, Pixels);

/// The strip's scroll position, moved to show the active tab each time [`Shown`] changes.
fn scroll_to(id: &SharedString, now: Shown, window: &mut Window, cx: &mut App) -> ScrollHandle {
    let key = SharedString::from(format!("{id}-scroll"));
    let state = window.use_keyed_state(key, cx, |_, _| (ScrollHandle::new(), None::<Shown>));
    let (scroll, shown) = state.read(cx).clone();
    if shown.as_ref() != Some(&now) {
        scroll.scroll_to_item(now.0);
        state.update(cx, |(_, shown), _| *shown = Some(now));
    }
    scroll
}

/// What drawing one tab takes.
struct Draw<'a> {
    theme: &'a Theme,
    group: SharedString,
    index: usize,
    active: usize,
    keyboard: bool,
    /// The taller strip, whose content the library pads and sizes differently.
    large: bool,
}

impl Draw<'_> {
    fn tab(&self, item: TabItem, on_close: Option<OnTab>) -> Tab {
        let colour = |token| paint(self.theme, Some(token));
        let hovered = colour(Token::InkBright);
        let (style, ink) = if self.index == self.active {
            (text::LABEL_STRONG, Token::InkBright)
        } else {
            (text::LABEL, Token::InkMuted)
        };
        let title = div()
            .typeset(style)
            .text_color(colour(ink))
            .group_hover(self.group.clone(), move |label| label.text_color(hovered))
            .child(item.title.clone());
        let content = div()
            .relative()
            .h_full()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S6)))
            .children(item.leading.map(|leading| self.leading(leading)))
            .child(title)
            .children(item.badge.map(|count| {
                div()
                    .typeset(text::READOUT)
                    .px(px(f32::from(space::S4)))
                    .bg(colour(Token::StatusAttention))
                    .text_color(colour(Token::Deck))
                    .child(count.to_string())
            }))
            .children(item.hint.map(|key| {
                div()
                    .typeset(text::READOUT)
                    .text_color(colour(Token::InkMuted))
                    .child(key)
            }))
            .children(self.close(item.closable, &item.title, on_close))
            .children((self.index == self.active).then(|| self.underline()));
        Tab::new()
            .group(self.group.clone())
            .aria_label(item.title)
            .child(content)
    }

    fn underline(&self) -> gpui::Div {
        // The library pads the content at each side, and clips to it.
        let padding = if self.large { space::S16 } else { space::S12 };
        let reach = px(-f32::from(padding));
        div()
            .absolute()
            .left(reach)
            .right(reach)
            .bottom_0()
            .h(px(f32::from(size::TAB_UNDERLINE)))
            .bg(paint(self.theme, Some(underline(self.keyboard))))
    }

    fn leading(&self, leading: Leading) -> gpui::AnyElement {
        match leading {
            Leading::Icon(icon) => Icon::new(icon)
                .with_size(px(f32::from(size::ICON)))
                .text_color(paint(self.theme, Some(Token::InkMuted)))
                .into_any_element(),
            Leading::Status(state) => svg()
                .path(state.asset().0)
                .flex_none()
                .size(px(f32::from(size::ICON)))
                .text_color(paint(self.theme, Some(state.token())))
                .into_any_element(),
        }
    }

    fn close(
        &self,
        closable: bool,
        title: &SharedString,
        on_close: Option<OnTab>,
    ) -> Option<gpui::Div> {
        let shown = close(closable, self.index, self.active);
        if shown == Close::None {
            return None;
        }
        let index = self.index;
        let id = SharedString::from(format!("{}-close", self.group));
        let button = IconButton::new(id, Lucide::Close, format!("Close {title}"), self.theme)
            .on_click(move |_, window, cx| {
                // The tab under the button would otherwise be selected as it closes.
                cx.stop_propagation();
                if let Some(handler) = &on_close {
                    handler(index, window, cx);
                }
            });
        Some(
            div()
                .when(shown == Close::OnHover, |slot| {
                    slot.invisible()
                        .group_hover(self.group.clone(), Styled::visible)
                })
                .child(button),
        )
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_closable_tab_shows_its_close_button_when_active_and_on_hover_otherwise() {
        let cases = [
            (false, 0, Close::None),
            (false, 1, Close::None),
            (true, 0, Close::OnHover),
            (true, 1, Close::Shown),
        ];

        for (closable, index, shown) in cases {
            assert_eq!(close(closable, index, 1), shown, "{closable} {index}");
        }
    }

    #[test]
    fn the_underline_takes_the_focus_colour_only_with_the_keyboard() {
        assert_eq!(underline(true), Token::Focus);
        assert_eq!(underline(false), Token::Line);
    }
}
