use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, Styled as _, Window, div, px, svg,
};
use gpui_component::TitleBar as Bar;
use ob_gui_api::control_ids::{
    ControlId, SCREEN_FLEET, TITLE_CLOSE_WINDOW, TITLE_SCREENSAVER, TITLE_SETTINGS, TITLE_SHORTCUTS,
};
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{Theme, Token};

use crate::click_log;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::icon::FULL_PATH;
use crate::lucide::Lucide;
use crate::tab_strip::{TabItem, TabStrip};

type OnScreen = Box<dyn Fn(usize, &mut Window, &mut App)>;
type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct TitleBar {
    screens: Vec<TabItem>,
    active: usize,
    theme: Theme,
    news: Option<AnyElement>,
    trailing: Option<AnyElement>,
    focused: Option<AnyElement>,
    on_screen: Option<OnScreen>,
    on_screensaver: Option<OnClick>,
    on_settings: Option<OnClick>,
    settings_open: bool,
    on_help: Option<OnClick>,
    on_close_window: Option<OnClick>,
}

impl TitleBar {
    pub(crate) fn new(screens: Vec<TabItem>, active: usize, theme: &Theme) -> Self {
        Self {
            screens,
            active,
            theme: theme.clone(),
            news: None,
            trailing: None,
            focused: None,
            on_screen: None,
            on_screensaver: None,
            on_settings: None,
            settings_open: false,
            on_help: None,
            on_close_window: None,
        }
    }

    /// Takes the width the screens and buttons leave.
    pub(crate) fn news(mut self, control: impl IntoElement) -> Self {
        self.news = Some(control.into_any_element());
        self
    }

    /// Before the settings button.
    pub(crate) fn trailing(mut self, controls: impl IntoElement) -> Self {
        self.trailing = Some(controls.into_any_element());
        self
    }

    /// In place of the screens and buttons; the window's own controls stay.
    pub(crate) fn focused(mut self, row: impl IntoElement) -> Self {
        self.focused = Some(row.into_any_element());
        self
    }

    pub(crate) fn on_screen(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_screen = Some(Box::new(handler));
        self
    }

    pub(crate) fn on_screensaver(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_screensaver = Some(Box::new(handler));
        self
    }

    pub(crate) fn on_settings(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_settings = Some(Box::new(handler));
        self
    }

    pub(crate) const fn settings_open(mut self, open: bool) -> Self {
        self.settings_open = open;
        self
    }

    pub(crate) fn on_help(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_help = Some(Box::new(handler));
        self
    }

    /// Replaces closing the window.
    pub(crate) fn on_close_window(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close_window = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for TitleBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let theme = self.theme;
        let button = |id: &'static str,
                      icon,
                      name: &'static str,
                      control: ControlId,
                      on_click: Option<OnClick>| {
            let button = IconButton::new(id, icon, name, &theme);
            match on_click {
                Some(on_click) => button.on_press(control, on_click),
                None => button,
            }
        };
        let open = self.settings_open;
        let settings = self.on_settings.map(|on_settings| {
            IconButton::new(
                "title-settings",
                Lucide::SlidersHorizontal,
                "Settings",
                &theme,
            )
            .on(open)
            .on_press(TITLE_SETTINGS, on_settings)
        });
        let screensaver = self.on_screensaver.map(|on_screensaver| {
            div()
                .debug_selector(|| "title-screensaver".to_owned())
                .child(button(
                    "title-screensaver",
                    Lucide::Moon,
                    "Start screensaver",
                    TITLE_SCREENSAVER,
                    Some(on_screensaver),
                ))
        });
        let help = button(
            "title-help",
            Lucide::CircleQuestionMark,
            "Keyboard shortcuts",
            TITLE_SHORTCUTS,
            self.on_help,
        );
        let screens = TabStrip::new("title-screens", self.screens, self.active, &theme)
            .keyboard(true)
            .tall()
            .when_some(self.on_screen.map(Rc::new), |strip, on_screen| {
                strip.on_press(SCREEN_FLEET, move |index, window, cx| {
                    on_screen(index, window, cx);
                })
            });
        let close = self.on_close_window;
        let close = move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
            click_log::record(TITLE_CLOSE_WINDOW, window, cx);
            match &close {
                Some(close) => close(event, window, cx),
                None => window.remove_window(),
            }
        };
        let bar = Bar::new()
            .h(px(f32::from(size::TITLE_BAR)))
            .bg(paint(&theme, Some(Token::Deck)))
            .pr(px(f32::from(space::S8)))
            .on_close_window(close);
        if let Some(focused) = self.focused {
            return bar.child(focused);
        }
        bar.child(
            div()
                    .flex()
                    .flex_1()
                    .w_0()
                    .min_w_0()
                    // without it the screens keep their full width and push help and close off a narrow window
                    .w_0()
                    .h_full()
                    .items_center()
                    .gap(px(f32::from(space::S4)))
                    .child(
                        svg()
                            .path(FULL_PATH)
                            .flex_none()
                            .size(px(f32::from(size::APP_ICON)))
                            .mr(px(f32::from(space::S8)))
                            .text_color(paint(&theme, Some(Token::InkBright))),
                    )
                    .child(div().min_w_0().h_full().child(screens))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w(px(f32::from(size::CONTROL_BAR)))
                            .justify_end()
                            .items_center()
                            .children(self.news),
                    )
                    .children(self.trailing)
                    .children(screensaver)
                    .children(settings)
                    .child(help),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Render, TestAppContext};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::kit;

    struct Harness;

    impl Render for Harness {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            TitleBar::new(vec![TabItem::new("Fleet")], 0, &Theme::darcula())
        }
    }

    /// A shorter tab leaves a second line above the bar's border.
    #[gpui::test]
    fn a_screen_tab_reaches_from_the_top_of_the_bar_to_its_border(cx: &mut TestAppContext) {
        cx.update(|cx| kit::init(&Theme::darcula(), cx));
        let (_, cx) = cx.add_window_view(|_, _| Harness);
        cx.run_until_parked();

        let tab = cx.debug_bounds("title-screens-0").expect("a tab");

        assert_eq!((tab.top(), tab.bottom()), (px(0.), px(43.)));
    }
}
