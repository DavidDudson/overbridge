//! The underline is `Focus` while the strip has the keyboard.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Window, div, px, svg,
};
use gpui_base::{Tab, Tabs};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{ControlId, TAB_CLOSE};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use crate::agent_status::AgentState;
use crate::click_log;
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::count_badge::count_badge;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;

type OnTab = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Leading {
    Icon(Lucide),
    Status(AgentState),
}

pub(crate) struct TabItem {
    title: SharedString,
    leading: Option<Leading>,
    badge: Option<u32>,
    closable: bool,
    control: Option<ControlId>,
}

impl TabItem {
    pub(crate) fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            leading: None,
            badge: None,
            closable: false,
            control: None,
        }
    }

    pub(crate) const fn leading(mut self, leading: Leading) -> Self {
        self.leading = Some(leading);
        self
    }

    pub(crate) const fn badge(mut self, count: u32) -> Self {
        self.badge = Some(count);
        self
    }

    /// What a press of this tab records, in place of the strip's own.
    pub(crate) const fn control(mut self, control: ControlId) -> Self {
        self.control = Some(control);
        self
    }

    pub(crate) const fn closable(mut self) -> Self {
        self.closable = true;
        self
    }
}

/// The close button's space is kept, so no tab moves.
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

/// The title bar marks its selected tab by the underline alone.
const fn sides(index: usize, active: usize, tall: bool) -> Option<Token> {
    match (index == active, tall) {
        (true, false) => Some(Token::Line),
        _ => None,
    }
}

#[derive(IntoElement)]
pub(crate) struct TabStrip {
    id: SharedString,
    items: Vec<TabItem>,
    active: usize,
    theme: Theme,
    keyboard: bool,
    tall: bool,
    on_select: Option<(ControlId, OnTab)>,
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
            tall: false,
            on_select: None,
            on_close: None,
        }
    }

    pub(crate) const fn keyboard(mut self, keyboard: bool) -> Self {
        self.keyboard = keyboard;
        self
    }

    /// Fills its parent's height and leaves the line under it to the parent.
    pub(crate) const fn tall(mut self) -> Self {
        self.tall = true;
        self
    }

    pub(crate) fn on_press(
        mut self,
        control: ControlId,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some((control, Rc::new(handler)));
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

fn selecting(tab: Tab, control: ControlId, index: usize, handler: OnTab, theme: &Theme) -> Tab {
    tab.clickable(theme).on_click(move |_, window, cx| {
        click_log::record(control, window, cx);
        handler(index, window, cx);
    })
}

impl RenderOnce for TabStrip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let title = self.items.get(self.active).map(|item| item.title.clone());
        let shown = (self.active, title, window.viewport_size().width);
        let scroll = scroll_to(&self.id, shown, window, cx);
        let count = self.items.len();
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
                    tall: self.tall,
                    count,
                };
                let own = item.control;
                let tab = draw.tab(item, self.on_close.clone());
                match self.on_select.clone() {
                    Some((control, handler)) => {
                        let control = own.unwrap_or(control);
                        selecting(tab, control, index, handler, &self.theme)
                    }
                    None => tab,
                }
            })
            .collect();
        let line = paint(&self.theme, Some(Token::Line));
        let strip = Tabs::new(self.id)
            .flex()
            .size_full()
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&scroll)
            .children(tabs);
        div()
            .relative()
            .w_full()
            .min_w_0()
            .map(|frame| {
                if self.tall {
                    frame.h_full()
                } else {
                    // Behind the tabs, so the selected underline covers it.
                    frame.flex_none().h(px(f32::from(size::PANE_HEADER))).child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .border_b_1()
                            .border_color(line),
                    )
                }
            })
            .child(strip)
    }
}

/// Tab place, title and window width.
type Shown = (usize, Option<SharedString>, Pixels);

/// Moves to show the active tab each time [`Shown`] changes.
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

struct Draw<'a> {
    theme: &'a Theme,
    group: SharedString,
    index: usize,
    active: usize,
    keyboard: bool,
    /// The taller strip is the title bar's, which fits every screen beside its buttons by padding less.
    tall: bool,
    count: usize,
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
            .flex()
            .items_center()
            .gap(px(f32::from(space::S6)))
            .children(item.leading.map(|leading| self.leading(leading)))
            .child(title)
            .children(item.badge.map(|count| {
                count_badge(usize::try_from(count).unwrap_or(usize::MAX)).text_color(colour(ink))
            }))
            .children(self.close(item.closable, &item.title, on_close));
        let selected = self.index == self.active;
        let padding = if self.tall { space::S8 } else { space::S12 };
        let focus = colour(Token::Focus);
        let group = self.group.clone();
        Tab::new(self.group.clone())
            .selected(selected)
            .set_position(self.index.saturating_add(1), self.count)
            .accessibility_label(item.title)
            .relative()
            .flex_none()
            .h_full()
            .px(px(f32::from(padding)))
            // Every tab keeps the room for its sides, so none moves when selected.
            .border_r_1()
            .when(self.index > 0, Styled::border_l_1)
            .border_color(paint(self.theme, sides(self.index, self.active, self.tall)))
            // The narrower padding keeps the label still under the wider ring.
            .focus_visible(move |style| {
                style
                    .border_2()
                    .border_color(focus)
                    .px(px(f32::from(padding) - 1.))
            })
            .group(self.group.clone())
            .debug_selector(move || group.to_string())
            .child(content)
            .children(selected.then(|| self.underline()))
    }

    fn underline(&self) -> gpui::Div {
        div()
            .absolute()
            .left_0()
            .right_0()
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
            .on_press(TAB_CLOSE, move |_, window, cx| {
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
    fn only_a_selected_tab_outside_the_title_bar_has_sides() {
        let cases = [
            (0, false, None),
            (0, true, None),
            (1, false, Some(Token::Line)),
            (1, true, None),
        ];

        for (index, tall, side) in cases {
            assert_eq!(sides(index, 1, tall), side, "{index} {tall}");
        }
    }

    #[test]
    fn the_underline_takes_the_focus_colour_only_with_the_keyboard() {
        assert_eq!(underline(true), Token::Focus);
        assert_eq!(underline(false), Token::Line);
    }
}
