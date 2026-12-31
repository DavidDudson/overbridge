//! One thing an agent did: verb, reason, argument and result, over its output and the calls made inside it.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ClickEvent, Div, ElementId, FontFeatures, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, Stateful, Styled as _, Window, div, px,
};
use gpui_component::collapsible::Collapsible;
use ob_gui_api::control_ids::{
    ControlId, TOOL_CALL_DIFF, TOOL_CALL_EDIT, TOOL_CALL_SHOW_ALL, TOOL_CALL_STOP, TOOL_CALL_WEB,
};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use crate::click_log::Press as _;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;

/// Shown before "Show all".
const OUTPUT_LINES: usize = 12;
/// Drawn before "Show all", so a huge line is not laid out on every render.
const LINE_CHARS: usize = 2000;

type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone)]
pub(crate) enum Outcome {
    /// For this long.
    Live(SharedString),
    /// With what it found, if that is worth a word.
    Done(Option<SharedString>),
    /// Held until the user answers a request or a plan.
    Waiting(SharedString),
    Passed(SharedString),
    Failed(SharedString),
}

impl Outcome {
    const fn live(&self) -> bool {
        matches!(self, Self::Live(_))
    }

    /// `StatusRunning` never colours text.
    const fn look(&self) -> (Token, Token) {
        match self {
            Self::Live(_) => (Token::InkMuted, Token::StatusRunning),
            Self::Done(_) => (Token::InkMuted, Token::Line),
            Self::Waiting(_) => (Token::StatusAttention, Token::StatusAttention),
            Self::Passed(_) => (Token::StatusDone, Token::Line),
            Self::Failed(_) => (Token::StatusFailed, Token::StatusFailed),
        }
    }

    fn words(&self) -> Option<SharedString> {
        match self {
            Self::Live(words)
            | Self::Waiting(words)
            | Self::Passed(words)
            | Self::Failed(words) => Some(words.clone()),
            Self::Done(words) => words.clone(),
        }
    }

    /// A running call opens until the user says otherwise; a finished one is one line.
    const fn open(&self, chosen: Option<bool>) -> bool {
        match (self, chosen) {
            (_, Some(open)) => open,
            (Self::Live(_), None) => true,
            (Self::Done(_) | Self::Waiting(_) | Self::Passed(_) | Self::Failed(_), None) => false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Keep {
    /// A finished call shows its start.
    Head,
    /// A running one shows its end.
    Tail,
    All,
}

/// Also the line count when some is left out.
fn shown(output: &str, keep: Keep) -> (String, Option<usize>) {
    let lines: Vec<&str> = output.lines().collect();
    let total = lines.len();
    let (skip, take, width) = match keep {
        Keep::Head => (0, OUTPUT_LINES, LINE_CHARS),
        Keep::Tail => (total.saturating_sub(OUTPUT_LINES), OUTPUT_LINES, LINE_CHARS),
        Keep::All => (0, total, usize::MAX),
    };
    let mut cut = total > take;
    let kept: Vec<String> = lines
        .into_iter()
        .skip(skip)
        .take(take)
        .map(|line| match line.char_indices().nth(width) {
            Some((end, _)) => {
                cut = true;
                format!("{}\u{2026}", line.get(..end).unwrap_or(line))
            }
            None => line.to_owned(),
        })
        .collect();
    (kept.join("\n"), cut.then_some(total))
}

#[derive(IntoElement)]
pub(crate) struct ToolCall {
    id: ElementId,
    verb: SharedString,
    reason: SharedString,
    argument: SharedString,
    outcome: Outcome,
    theme: Theme,
    changed: Option<(u32, u32)>,
    output: SharedString,
    script: SharedString,
    error: SharedString,
    open: Option<bool>,
    all: bool,
    nested: Vec<Self>,
    on_toggle: Option<(ControlId, OnToggle)>,
    on_show_all: Option<OnClick>,
    on_stop: Option<OnClick>,
    on_diff: Option<OnClick>,
    on_edit: Option<OnClick>,
    on_web: Option<OnClick>,
}

impl ToolCall {
    /// `verb` is a short past or present word and `argument` the file or command.
    pub(crate) fn new(
        id: impl Into<ElementId>,
        verb: impl Into<SharedString>,
        argument: impl Into<SharedString>,
        outcome: Outcome,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            verb: verb.into(),
            reason: SharedString::default(),
            argument: argument.into(),
            outcome,
            theme: theme.clone(),
            changed: None,
            output: SharedString::default(),
            script: SharedString::default(),
            error: SharedString::default(),
            open: None,
            all: false,
            nested: Vec::new(),
            on_toggle: None,
            on_show_all: None,
            on_stop: None,
            on_diff: None,
            on_edit: None,
            on_web: None,
        }
    }

    pub(crate) fn reason(mut self, reason: impl Into<SharedString>) -> Self {
        self.reason = reason.into();
        self
    }

    pub(crate) const fn changed(mut self, added: u32, removed: u32) -> Self {
        self.changed = Some((added, removed));
        self
    }

    pub(crate) fn output(mut self, output: impl Into<SharedString>) -> Self {
        self.output = output.into();
        self
    }

    /// The code it ran, drawn after its calls and before its output.
    pub(crate) fn script(mut self, script: impl Into<SharedString>) -> Self {
        self.script = script.into();
        self
    }

    /// The first line saying why it failed, drawn under the row.
    pub(crate) fn error(mut self, error: impl Into<SharedString>) -> Self {
        self.error = error.into();
        self
    }

    /// Overrides the outcome's own.
    pub(crate) const fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub(crate) const fn all(mut self, all: bool) -> Self {
        self.all = all;
        self
    }

    /// A sub-agent's calls.
    pub(crate) fn nested(mut self, calls: Vec<Self>) -> Self {
        self.nested = calls;
        self
    }

    /// Gets whether the call should now be open.
    pub(crate) fn on_press(
        mut self,
        control: ControlId,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some((control, Rc::new(handler)));
        self
    }

    pub(crate) fn on_show_all(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_show_all = Some(Rc::new(handler));
        self
    }

    /// Stops this call, not the turn. Offered only while it runs.
    pub(crate) fn on_stop(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_stop = Some(Rc::new(handler));
        self
    }

    pub(crate) fn on_diff(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_diff = Some(Rc::new(handler));
        self
    }

    /// Opens the changed file in the editor.
    pub(crate) fn on_edit(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_edit = Some(Rc::new(handler));
        self
    }

    /// Opens the changed file on the forge.
    pub(crate) fn on_web(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_web = Some(Rc::new(handler));
        self
    }

    fn jump(
        &self,
        (name, label, icon): (&'static str, &'static str, Lucide),
        control: ControlId,
        handler: OnClick,
    ) -> IconButton {
        IconButton::new(self.child(name), icon, label, &self.theme).on_press(
            control,
            move |event, window, cx| {
                cx.stop_propagation();
                handler(event, window, cx);
            },
        )
    }

    fn child(&self, name: &'static str) -> ElementId {
        ElementId::from((self.id.clone(), name))
    }

    fn muted(&self) -> Div {
        div()
            .typeset(text::READOUT)
            .text_color(paint(&self.theme, Some(Token::InkMuted)))
    }

    fn diff_counts(&mut self) -> Option<Stateful<Div>> {
        let (added, removed) = self.changed?;
        let edge = paint(&self.theme, Some(Token::Edge));
        let count = |token, text: String| {
            div()
                .text_color(paint(&self.theme, Some(token)))
                .child(text)
        };
        let on_diff = self.on_diff.take();
        let focus = paint(&self.theme, Some(Token::Focus));
        let counts = div()
            .id(self.child("diff"))
            .flex()
            .flex_none()
            .gap(px(f32::from(space::S6)))
            .px(px(f32::from(space::S6)))
            .typeset(text::READOUT)
            .border_1()
            .border_color(paint(&self.theme, Some(Token::Line)))
            .rounded(px(f32::from(radius::CONTROL)))
            .child(count(Token::StatusDone, format!("+{added}")))
            .child(count(Token::StatusFailed, format!("\u{2212}{removed}")))
            .when_some(on_diff, |button, handler| {
                let hover = paint(&self.theme, Some(Token::Hull));
                button
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(move |style| style.border_color(edge).bg(hover))
                    .focus_visible(move |style| style.border_color(focus))
                    .on_press(TOOL_CALL_DIFF, move |event, window, cx| {
                        cx.stop_propagation();
                        handler(event, window, cx);
                    })
            });
        Some(counts)
    }

    fn row(&mut self) -> Stateful<Div> {
        let changed = self.diff_counts();
        let stop = self
            .on_stop
            .take()
            .filter(|_| self.outcome.live())
            .map(|handler| {
                Button::new(self.child("stop"), "Stop", &self.theme)
                    .in_bar()
                    .on_press(TOOL_CALL_STOP, move |event, window, cx| {
                        cx.stop_propagation();
                        handler(event, window, cx);
                    })
            });
        let edit = self.on_edit.take().map(|handler| {
            let button = ("edit", "Open in editor", Lucide::Pencil);
            self.jump(button, TOOL_CALL_EDIT, handler)
        });
        let web = self.on_web.take().map(|handler| {
            let button = ("web", "Open the file on the web", Lucide::ExternalLink);
            self.jump(button, TOOL_CALL_WEB, handler)
        });
        let what = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .typeset(text::LABEL)
                    .text_color(paint(&self.theme, Some(Token::InkBright)))
                    .child(self.reason.clone()),
            )
            .child(
                self.muted()
                    .min_w_0()
                    .truncate()
                    .child(self.argument.clone()),
            );
        let ink = paint(&self.theme, Some(self.outcome.look().0));
        let focus = paint(&self.theme, Some(Token::Focus));
        let open = self.outcome.open(self.open);
        div()
            .id(self.child("row"))
            .flex()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .min_h(px(f32::from(size::PANE_HEADER)))
            .px(px(f32::from(space::S12)))
            .border_1()
            .border_color(paint(&self.theme, None))
            .child(
                self.muted()
                    .flex_none()
                    .w(px(f32::from(size::VERB_COLUMN)))
                    .child(self.verb.clone()),
            )
            .child(what)
            .children(self.outcome.words().map(|words| {
                div()
                    .flex_none()
                    .typeset(text::READOUT)
                    .text_color(ink)
                    .child(words)
            }))
            .children(changed)
            .children(edit)
            .children(web)
            .children(stop)
            .when_some(self.on_toggle.take(), |row, (control, handler)| {
                row.clickable(&self.theme)
                    .tab_index(0)
                    .focus_visible(move |style| style.border_color(focus))
                    .on_press(control, move |_, window, cx| handler(!open, window, cx))
            })
    }

    fn error_line(&self) -> Option<Div> {
        (!self.error.is_empty()).then(|| {
            block(indent()).child(
                div()
                    .w_full()
                    .truncate()
                    .typeset(text::CODE)
                    .text_color(paint(&self.theme, Some(Token::StatusFailed)))
                    .child(self.error.clone()),
            )
        })
    }

    fn show_all(&mut self, total: usize) -> Option<Button> {
        let handler = self.on_show_all.take()?;
        let label = if total > OUTPUT_LINES {
            format!("Show all {total} lines")
        } else {
            "Show all".to_owned()
        };
        let button = Button::new(self.child("all"), label, &self.theme)
            .variant(Variant::Ghost)
            .on_press(TOOL_CALL_SHOW_ALL, move |event, window, cx| {
                handler(event, window, cx);
            });
        Some(button)
    }

    fn script_block(&mut self) -> Option<Div> {
        if self.script.is_empty() {
            return None;
        }
        let keep = if self.all { Keep::All } else { Keep::Head };
        let (lines, total) = shown(&self.script, keep);
        let more = total.and_then(|total| self.show_all(total));
        let block = block(indent())
            .border_l(px(f32::from(space::S2)))
            .border_color(paint(&self.theme, Some(Token::Line)))
            .child(
                self.muted()
                    .typeset(text::CODE)
                    .font_features(FontFeatures::disable_ligatures())
                    .child(lines),
            )
            .children(more);
        Some(block)
    }

    fn output_block(&mut self) -> Option<Div> {
        if self.output.is_empty() {
            return None;
        }
        let keep = match (self.all, self.outcome.live()) {
            (true, _) => Keep::All,
            (false, true) => Keep::Tail,
            (false, false) => Keep::Head,
        };
        let (lines, total) = shown(&self.output, keep);
        let more = total.and_then(|total| self.show_all(total));
        let block = block(indent())
            .border_l(px(f32::from(space::S2)))
            .border_color(paint(&self.theme, Some(self.outcome.look().1)))
            .child(
                self.muted()
                    .typeset(text::CODE)
                    .font_features(FontFeatures::disable_ligatures())
                    .child(lines),
            )
            .children(more);
        Some(block)
    }
}

impl RenderOnce for ToolCall {
    fn render(mut self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let open = self.outcome.open(self.open);
        let row = self.row();
        let error = self.error_line();
        let script = open.then(|| self.script_block()).flatten();
        let output = open.then(|| self.output_block()).flatten();
        let ran_script = !self.script.is_empty();
        let line = paint(&self.theme, Some(Token::Line));
        let nested = (open && !self.nested.is_empty()).then(|| {
            block(px(f32::from(space::S16.saturating_add(space::S4))))
                .border_l_1()
                .border_color(line)
                .children(self.nested)
        });
        // A script reads calls first, then code, then result; anything else its own output first.
        let content = div().flex().flex_col();
        let content = if ran_script {
            content.children(nested).children(script).children(output)
        } else {
            content.children(output).children(nested)
        };
        Collapsible::new()
            .open(open)
            .w_full()
            .max_w(px(f32::from(size::READING)))
            .child(row)
            .children(error)
            .content(content)
    }
}

fn indent() -> gpui::Pixels {
    px(f32::from(size::VERB_COLUMN.saturating_add(space::S16)))
}

fn block(indent: gpui::Pixels) -> Div {
    div()
        .flex()
        .flex_col()
        .items_start()
        .ml(indent)
        .pl(px(f32::from(space::S8)))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn an_outcome_sets_its_ink_its_bar_and_whether_it_opens_itself() {
        use Token::{InkMuted, Line, StatusAttention, StatusDone, StatusFailed, StatusRunning};
        let words = || SharedString::from("x");
        // (outcome, ink, bar, open unasked)
        let cases = [
            (Outcome::Live(words()), InkMuted, StatusRunning, true),
            (Outcome::Done(None), InkMuted, Line, false),
            (
                Outcome::Waiting(words()),
                StatusAttention,
                StatusAttention,
                false,
            ),
            (Outcome::Passed(words()), StatusDone, Line, false),
            (Outcome::Failed(words()), StatusFailed, StatusFailed, false),
        ];

        for (outcome, ink, bar, open) in cases {
            assert_eq!(outcome.look(), (ink, bar), "{outcome:?}");
            assert_eq!(outcome.open(None), open, "{outcome:?}");
            assert_eq!(outcome.open(Some(!open)), !open, "{outcome:?}");
        }
    }

    #[test]
    fn long_output_keeps_its_head_or_its_tail() {
        let output = (1..=14)
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        // (keep, lines, total when cut)
        let cases = [
            (
                Keep::Head,
                "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12",
                Some(14),
            ),
            (
                Keep::Tail,
                "3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14",
                Some(14),
            ),
            (
                Keep::All,
                "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14",
                None,
            ),
        ];

        for (keep, lines, total) in cases {
            assert_eq!(shown(&output, keep), (lines.to_owned(), total), "{keep:?}");
        }
    }

    #[test]
    fn a_huge_line_is_cut_until_all_is_asked_for() {
        let output = "x".repeat(2001);
        // (keep, characters drawn, total when cut)
        let cases = [
            (Keep::Head, 2001, Some(1)),
            (Keep::Tail, 2001, Some(1)),
            (Keep::All, 2001, None),
        ];

        for (keep, drawn, total) in cases {
            let (lines, cut) = shown(&output, keep);
            assert_eq!((lines.chars().count(), cut), (drawn, total), "{keep:?}");
            assert_eq!(lines.ends_with('\u{2026}'), total.is_some(), "{keep:?}");
        }
    }
}
