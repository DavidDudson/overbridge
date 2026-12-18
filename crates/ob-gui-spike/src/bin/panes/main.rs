//! Spike: terminal, diff and browser panes as tabs in one GPUI window. F1/F2/F3 switch.
mod browser;
mod diff;
mod term;

use gpui::{
    App, AppContext, Bounds, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, ParentElement, Render,
    Styled, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};

struct Shell {
    tabs: [gpui::AnyView; 3],
    focus: [FocusHandle; 3],
    active: usize,
    term: Entity<term::TermPane>,
    browser: Entity<browser::BrowserPane>,
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(handle) = self.focus.get(self.active) {
            if !handle.is_focused(window) {
                handle.focus(window, cx);
            }
        }
        let label = |ix: usize, text: &'static str, active: usize| {
            div().px_3().bg(rgb(if ix == active { 0x45475a } else { 0x181825 })).text_color(rgb(0xcdd6f4)).child(text)
        };
        let body = self.tabs.get(self.active).cloned();
        div()
            .id("shell")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _w, cx| {
                let ix = match event.keystroke.key.as_str() {
                    "f1" => 0,
                    "f2" => 1,
                    "f3" => 2,
                    "f4" => {
                        this.browser.read(cx).report();
                        return;
                    }
                    _ => return,
                };
                this.active = ix;
                cx.notify();
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e2e))
            .child(
                div().h(px(24.0)).flex().flex_row().child(label(0, "F1 terminal", self.active)).child(label(1, "F2 diff", self.active)).child(label(2, "F3 browser", self.active)),
            )
            .child(div().flex_1().children(body))
    }
}

fn main() {
    let pane = std::env::var("OB_PANE").ok();
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1280.0), px(760.0)), cx);
        let opened = cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            move |window, cx| {
                let command = std::env::var("OB_TERM_CMD").ok().map(|c| c.split_whitespace().map(str::to_owned).collect());
                let term = cx.new(|cx| term::TermPane::new(cx, command));
                let range = std::env::var("OB_DIFF_RANGE").unwrap_or_else(|_| "HEAD~3".to_owned());
                let diff = cx.new(|_| diff::DiffPane::new(&range));
                let url = std::env::var("OB_URL").unwrap_or_else(|_| "https://example.com".to_owned());
                let browser = cx.new(|cx| browser::BrowserPane::new(cx, &url, 9333, "/tmp/ob-gui-spike-chromium"));
                let focus = [term.focus_handle(cx), cx.focus_handle(), browser.focus_handle(cx)];
                let active = match pane.as_deref() {
                    Some("diff") => 1,
                    Some("browser") => 2,
                    _ => 0,
                };
                let _ = window;
                cx.new(|_| Shell {
                    tabs: [term.clone().into(), diff.into(), browser.clone().into()],
                    focus,
                    active,
                    term,
                    browser,
                })
            },
        );
        opened.detach_and_log_err(cx);
        cx.activate(true);
    });
}
