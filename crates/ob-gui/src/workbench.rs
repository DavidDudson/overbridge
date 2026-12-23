//! `Workbench`: the window's frame. Bars at the top and bottom, and between them a sidebar, the thread and the work
//! column. A narrow window turns the work column into a tab, a narrower one also turns the sidebar into the rail.

use gpui::{
    AnyElement, App, Div, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled,
    Window, div, px,
};
use ob_gui_api::metrics::size;
use ob_gui_api::{Theme, Token};

use crate::controls::paint;
use crate::tab_strip::{TabItem, TabStrip};

type OnSide = Box<dyn Fn(Side, &mut Window, &mut App)>;

/// Which of the two shows when they share the middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Thread,
    Work,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sidebar {
    Full,
    Rail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
    Column,
    Tab,
}

/// The shape a window of `width` logical pixels takes.
fn arrange(width: f32) -> (Sidebar, Work) {
    let sidebar = if width < f32::from(size::RAIL_BELOW) {
        Sidebar::Rail
    } else {
        Sidebar::Full
    };
    let work = if width < f32::from(size::WORK_TAB_BELOW) {
        Work::Tab
    } else {
        Work::Column
    };
    (sidebar, work)
}

/// The work column: what it is called as a tab, and how wide it is as a column.
struct WorkSlot {
    title: SharedString,
    width: u16,
    content: AnyElement,
}

#[derive(IntoElement)]
pub(crate) struct Workbench {
    theme: Theme,
    width: Option<f32>,
    title: Option<AnyElement>,
    banner: Option<AnyElement>,
    sidebar: Option<(u16, AnyElement)>,
    rail: Option<AnyElement>,
    thread: Option<AnyElement>,
    work: Option<WorkSlot>,
    status: Option<AnyElement>,
    side: Side,
    keyboard: bool,
    on_side: Option<OnSide>,
}

impl Workbench {
    pub(crate) fn new(theme: &Theme) -> Self {
        Self {
            theme: theme.clone(),
            width: None,
            title: None,
            banner: None,
            sidebar: None,
            rail: None,
            thread: None,
            work: None,
            status: None,
            side: Side::Thread,
            keyboard: false,
            on_side: None,
        }
    }

    /// Arranges for this width instead of the window's.
    pub(crate) const fn at_width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub(crate) fn title(mut self, bar: impl IntoElement) -> Self {
        self.title = Some(bar.into_any_element());
        self
    }

    /// A line across the window under the title bar.
    pub(crate) fn banner(mut self, banner: impl IntoElement) -> Self {
        self.banner = Some(banner.into_any_element());
        self
    }

    pub(crate) fn sidebar(mut self, width: u16, content: impl IntoElement) -> Self {
        self.sidebar = Some((width, content.into_any_element()));
        self
    }

    /// What stands in for the sidebar in a narrow window.
    pub(crate) fn rail(mut self, content: impl IntoElement) -> Self {
        self.rail = Some(content.into_any_element());
        self
    }

    pub(crate) fn thread(mut self, content: impl IntoElement) -> Self {
        self.thread = Some(content.into_any_element());
        self
    }

    pub(crate) fn work(
        mut self,
        title: impl Into<SharedString>,
        width: u16,
        content: impl IntoElement,
    ) -> Self {
        self.work = Some(WorkSlot {
            title: title.into(),
            width,
            content: content.into_any_element(),
        });
        self
    }

    pub(crate) fn status(mut self, bar: impl IntoElement) -> Self {
        self.status = Some(bar.into_any_element());
        self
    }

    /// Which side shows while the work column is a tab.
    pub(crate) const fn side(mut self, side: Side) -> Self {
        self.side = side;
        self
    }

    /// Whether the tab that shows has the keyboard.
    pub(crate) const fn keyboard(mut self, keyboard: bool) -> Self {
        self.keyboard = keyboard;
        self
    }

    pub(crate) fn on_side(
        mut self,
        handler: impl Fn(Side, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_side = Some(Box::new(handler));
        self
    }
}

/// A column that keeps to its share of the window.
fn column(content: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .h_full()
        .min_w_0()
        .overflow_hidden()
        .child(content)
}

fn fixed(width: u16, content: impl IntoElement) -> Div {
    column(content).flex_none().w(px(f32::from(width)))
}

/// The tabs that pick a side, telling the caller which.
fn side_tabs(strip: TabStrip, on_side: Option<OnSide>) -> TabStrip {
    let Some(on_side) = on_side else {
        return strip;
    };
    strip.on_select(move |index, window, cx| {
        let side = if index == 0 { Side::Thread } else { Side::Work };
        on_side(side, window, cx);
    })
}

impl RenderOnce for Workbench {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let width = self
            .width
            .unwrap_or_else(|| f32::from(window.viewport_size().width));
        let (sidebar, work) = arrange(width);
        let line = paint(&self.theme, Some(Token::Line));
        let left = match sidebar {
            Sidebar::Full => self.sidebar.map(|(width, content)| fixed(width, content)),
            Sidebar::Rail => self.rail.map(|content| fixed(size::RAIL, content)),
        };
        let left = left.map(|pane| pane.border_r_1().border_color(line));
        let thread = self.thread.map(column);
        let (middle, right) = match (work, self.work) {
            (_, None) => (thread, None),
            (Work::Column, Some(slot)) => {
                let right = fixed(slot.width, slot.content)
                    .border_l_1()
                    .border_color(line);
                (thread, Some(right))
            }
            (Work::Tab, Some(slot)) => {
                let tabs = vec![TabItem::new("Thread"), TabItem::new(slot.title)];
                let active = usize::from(self.side == Side::Work);
                let strip = side_tabs(
                    TabStrip::new("workbench-side", tabs, active, &self.theme)
                        .keyboard(self.keyboard),
                    self.on_side,
                );
                let shown = match self.side {
                    Side::Thread => thread,
                    Side::Work => Some(column(slot.content)),
                };
                let middle = column(strip).children(
                    shown.map(|pane| div().flex().flex_col().flex_1().min_h_0().child(pane)),
                );
                (Some(middle), None)
            }
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(paint(&self.theme, Some(Token::Deck)))
            .children(self.title)
            .children(self.banner)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(left)
                    .children(middle.map(Styled::flex_1))
                    .children(right),
            )
            .children(self.status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrower_window_folds_the_work_column_then_the_sidebar() {
        let cases = [
            (1100.0, (Sidebar::Full, Work::Column)),
            (1099.0, (Sidebar::Full, Work::Tab)),
            (800.0, (Sidebar::Full, Work::Tab)),
            (799.0, (Sidebar::Rail, Work::Tab)),
        ];
        for (width, expected) in cases {
            assert_eq!(arrange(width), expected, "{width}");
        }
    }
}
