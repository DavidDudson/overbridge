//! `TitleBar`: the window's top line. The app icon and name, the screen tabs, settings, keyboard help and the window controls.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window,
    div, px, svg,
};
use gpui_component::TitleBar as Bar;
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::fonts::Typeset as _;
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
    trailing: Option<AnyElement>,
    on_screen: Option<OnScreen>,
    on_settings: Option<OnClick>,
    on_help: Option<OnClick>,
    on_close_window: Option<OnClick>,
}

impl TitleBar {
    pub(crate) fn new(screens: Vec<TabItem>, active: usize, theme: &Theme) -> Self {
        Self {
            screens,
            active,
            theme: theme.clone(),
            trailing: None,
            on_screen: None,
            on_settings: None,
            on_help: None,
            on_close_window: None,
        }
    }

    /// Controls of the view that fills the window, before the settings button.
    pub(crate) fn trailing(mut self, controls: impl IntoElement) -> Self {
        self.trailing = Some(controls.into_any_element());
        self
    }

    pub(crate) fn on_screen(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_screen = Some(Box::new(handler));
        self
    }

    pub(crate) fn on_settings(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_settings = Some(Box::new(handler));
        self
    }

    pub(crate) fn on_help(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_help = Some(Box::new(handler));
        self
    }

    /// Takes over the close button, which otherwise closes the window.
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
        let button = |id: &'static str, icon, name: &'static str, on_click: Option<OnClick>| {
            let button = IconButton::new(id, icon, name, &theme);
            match on_click {
                Some(on_click) => button.on_click(on_click),
                None => button,
            }
        };
        let settings = self.on_settings.map(|on_settings| {
            button(
                "title-settings",
                Lucide::SlidersHorizontal,
                "Settings",
                Some(on_settings),
            )
        });
        let help = button(
            "title-help",
            Lucide::CircleQuestionMark,
            "Keyboard shortcuts",
            self.on_help,
        );
        let screens = TabStrip::new("title-screens", self.screens, self.active, &theme)
            .keyboard(true)
            .tall()
            .when_some(self.on_screen.map(Rc::new), |strip, on_screen| {
                strip.on_select(move |index, window, cx| on_screen(index, window, cx))
            });
        let close = self.on_close_window;
        Bar::new()
            .h(px(f32::from(size::TITLE_BAR)))
            .bg(paint(&theme, Some(Token::Deck)))
            .pr(px(f32::from(space::S4)))
            .when_some(close, |bar, close| bar.on_close_window(close))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap(px(f32::from(space::S4)))
                    .child(
                        svg()
                            .path(FULL_PATH)
                            .flex_none()
                            .size(px(f32::from(size::APP_ICON)))
                            .text_color(paint(&theme, Some(Token::InkBright))),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(f32::from(space::S8)))
                            .typeset(text::LABEL_STRONG)
                            .text_color(paint(&theme, Some(Token::InkBright)))
                            .child("overbridge"),
                    )
                    .child(div().flex_1().min_w_0().child(screens))
                    .children(self.trailing)
                    .children(settings)
                    .child(help),
            )
    }
}
