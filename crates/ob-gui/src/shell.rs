use std::collections::HashSet;
use std::io::Write as _;
use std::time::Instant;

use gpui::{App, Context, FocusHandle, IntoElement, KeyDownEvent, Render, Window, div, px, rgb};
use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};
use ob_gui_api::{Key, Modifiers, Palette, Theme, Token};
use ob_terminal_gpui::PaneKind;

use crate::controller::{Controller, Outcome};
use crate::options::Options;
use crate::terminals::{Terminals, root_from};
use crate::workspace_list;

const PALETTE_WIDTH: f32 = 520.0;
const PALETTE_TOP: f32 = 60.0;
const PALETTE_ROWS: usize = 8;
const PALETTE_PAD: f32 = 8.0;
const LIST_WIDTH: f32 = 360.0;

/// The root view of the window.
pub(crate) struct Shell {
    started: Instant,
    options: Options,
    theme: Theme,
    controller: Controller,
    focus: FocusHandle,
    reported: bool,
    terminals: Terminals,
    /// Workspaces whose tab shows the shell instead of the agent.
    shells: HashSet<String>,
}

impl Shell {
    pub(crate) fn new(
        started: Instant,
        options: Options,
        theme: Theme,
        controller: Controller,
        focus: FocusHandle,
    ) -> Self {
        Self {
            started,
            options,
            theme,
            controller,
            focus,
            reported: false,
            shells: HashSet::new(),
            terminals: Terminals::new(root_from(|name| std::env::var(name).ok())),
        }
    }

    /// The pane a workspace's tab shows: the agent, or the shell after Alt-S.
    fn kind_of(&self, workspace: &str) -> PaneKind {
        if self.shells.contains(workspace) {
            PaneKind::Shell
        } else {
            PaneKind::Claude
        }
    }

    /// Switch the focused tab between the agent and the shell.
    fn toggle_shell(&mut self) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if !self.shells.remove(&workspace) {
            self.shells.insert(workspace);
        }
    }

    /// Show the shell and type the resume line for the focused workspace's session into it.
    fn resume_in_shell(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        self.shells.insert(workspace.clone());
        self.focus_tab(window, cx);
        if let Err(message) = self.terminals.resume_in_shell(&workspace) {
            writeln!(std::io::stderr(), "ob-gui: resume {workspace}: {message}")
                .unwrap_or_default();
        }
    }

    /// Give the keyboard to the pane of the focused tab, starting its session on first use.
    fn focus_tab(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        let kind = self.kind_of(&workspace);
        self.terminals.ensure(&workspace, kind, cx);
        if let Some(handle) = self.terminals.focus_handle(&workspace, kind, cx) {
            window.focus(&handle, cx);
        }
    }

    /// The pane of the focused tab, or a line saying why there is none.
    fn pane_area(&mut self) -> Option<gpui::AnyElement> {
        let workspace = self.controller.workspaces().focused()?.to_owned();
        let kind = self.kind_of(&workspace);
        Some(match self.terminals.view(&workspace, kind) {
            Ok(view) => view,
            Err(message) => div()
                .p(px(PALETTE_PAD))
                .text_color(rgb(self.theme.color(Token::Danger).hex()))
                .child(format!("{workspace}: {message}"))
                .into_any_element(),
        })
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = [
            (keystroke.modifiers.control, Modifiers::CTRL),
            (keystroke.modifiers.shift, Modifiers::SHIFT),
            (keystroke.modifiers.alt, Modifiers::ALT),
        ]
        .into_iter()
        .filter(|(held, _)| *held)
        .fold(Modifiers::NONE, |all, (_, modifier)| all.with(modifier));
        let key = Key {
            name: keystroke.key.clone(),
            modifiers,
        };
        match self.controller.press(&key, keystroke.key_char.as_deref()) {
            Outcome::Idle => {}
            Outcome::Quit => cx.quit(),
            Outcome::Press(button) => {
                writeln!(std::io::stderr(), "ob-gui: press {button}").unwrap_or_default();
            }
        }
        if self.controller.workspaces().focused().is_some() {
            self.focus_tab(window, cx);
        }
        cx.notify();
    }

    fn palette_view(&self, palette: &Palette) -> impl IntoElement {
        let colour = |token: Token| rgb(self.theme.color(token).hex());
        let rows: Vec<_> = palette
            .matches()
            .take(PALETTE_ROWS)
            .enumerate()
            .map(|(index, command)| {
                let background = if index == palette.highlighted() {
                    Token::Selection
                } else {
                    Token::Panel
                };
                div()
                    .px(px(PALETTE_PAD))
                    .bg(colour(background))
                    .child(command.title.clone())
            })
            .collect();
        div()
            .absolute()
            .top(px(PALETTE_TOP))
            .left(px(PALETTE_PAD))
            .w(px(PALETTE_WIDTH))
            .flex()
            .flex_col()
            .border_1()
            .border_color(colour(Token::Border))
            .bg(colour(Token::Panel))
            .child(
                div()
                    .px(px(PALETTE_PAD))
                    .text_color(colour(Token::Accent))
                    .child(format!("> {}", palette.query())),
            )
            .children(rows)
    }
}

/// Alt-Escape takes the keyboard back from a terminal pane to the workspace list.
fn is_leave(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "escape"
}

/// Alt-S switches the tab between the agent and the shell.
fn is_toggle_shell(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "s"
}

/// Ctrl-Alt-C types the command that resumes the agent's session in the real `claude` TUI into the shell.
fn is_resume(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.modifiers.control && event.keystroke.key == "c"
}

/// Alt-] and Alt-[ move to the next and the previous tab.
fn tab_step(event: &KeyDownEvent) -> Option<bool> {
    let keystroke = &event.keystroke;
    match (keystroke.modifiers.alt, keystroke.key.as_str()) {
        (true, "]") => Some(true),
        (true, "[") => Some(false),
        _ => None,
    }
}

fn on_first_frame(options: Options, started: Instant, cx: &App) {
    if options.report_first_frame {
        writeln!(
            std::io::stderr(),
            "first_frame_ms={:.1}",
            started.elapsed().as_secs_f64() * 1000.0
        )
        .unwrap_or_default();
    }
    if options.exit_after_first_frame {
        cx.quit();
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if !self.reported {
            self.reported = true;
            let started = self.started;
            let options = self.options;
            window.on_next_frame(move |_, cx| on_first_frame(options, started, cx));
            window.focus(&self.focus, cx);
        }
        let pane = self.pane_area();
        let palette = self
            .controller
            .palette()
            .map(|palette| self.palette_view(palette));
        div()
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if is_leave(event) {
                    window.focus(&this.focus, cx);
                } else if is_toggle_shell(event) {
                    this.toggle_shell();
                    this.focus_tab(window, cx);
                } else if is_resume(event) {
                    this.resume_in_shell(window, cx);
                } else if let Some(forward) = tab_step(event) {
                    this.controller.cycle_tab(forward);
                    this.focus_tab(window, cx);
                } else {
                    return;
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.on_key(event, window, cx);
            }))
            .bg(rgb(self.theme.color(Token::Background).hex()))
            .text_color(rgb(self.theme.color(Token::Foreground).hex()))
            .child(
                div()
                    .w(px(LIST_WIDTH))
                    .h_full()
                    .flex_none()
                    .child(workspace_list::list(
                        self.controller.workspaces(),
                        &self.theme,
                    )),
            )
            .children(pane.map(|pane| div().flex_1().h_full().child(pane)))
            .children(palette)
    }
}
