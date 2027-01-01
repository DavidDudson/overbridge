//! A command's output in the diff's place. The sides never change, so closing it shows the diff again.

use std::time::Duration;

use gpui::{
    AnyElement, ClipboardItem, Context, Div, FontFeatures, InteractiveElement as _,
    IntoElement as _, ListHorizontalSizingBehavior, ParentElement as _, Styled as _, UniformList,
    UniformListScrollHandle, WeakEntity, Window, div, px, uniform_list,
};
use ob_gui_api::control_ids::{
    OUTPUT_CLOSE, OUTPUT_COPY, OUTPUT_ERRORS, OUTPUT_EVERYTHING, OUTPUT_RUN_AGAIN, TOOL_CALL_TOGGLE,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Key, Theme, Token};
use ob_gui_chat::{errors_from, is_error};
use ob_gui_views::ActionCall;

use super::{Shell, pending_side, sdk_view};
use crate::controls::button::{Button, Variant};
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::thread::tool_call::ToolCall;

/// Drawn of one line, so a huge one is not laid out on every render.
const LINE_CHARS: usize = 2000;

/// What the pane shows of one call.
/// How long obd may take over a check it runs for a press.
const CHECK_LIMIT: Duration = Duration::from_secs(610);

pub(crate) struct Output {
    pub(crate) command: String,
    pub(crate) status: String,
    pub(crate) failed: bool,
    pub(crate) text: String,
    pub(crate) rerun: Option<String>,
}

struct Shown {
    ws: String,
    call: String,
    /// The user's pick; a failed command opens on its errors.
    everything: Option<bool>,
}

#[derive(Default)]
pub(super) struct OutputSide {
    shown: Option<Shown>,
    scroll: UniformListScrollHandle,
}

/// The first line of the errors view; none when everything is what there is to show.
fn first_shown(lines: &[&str], failed: bool, everything: Option<bool>) -> Option<usize> {
    let wanted = !everything.unwrap_or(!failed);

    errors_from(lines).filter(|_| wanted)
}

fn output_of(shell: &Shell, ws: &str, call: &str) -> Option<Output> {
    shell.sdk.thread(ws)?.output(call)
}

/// Whether the diff of `ws` is covered by a command's output.
pub(super) fn covering(shell: &Shell, ws: &str) -> bool {
    let on_screen = shell.diff_on_screen().as_deref() == Some(ws);

    on_screen
        && shell.output.shown.as_ref().is_some_and(|shown| {
            shown.ws == ws
                && shell
                    .sdk
                    .thread(ws)
                    .is_some_and(|thread| thread.has_output(&shown.call))
        })
}

/// Shows the diff of the focused workspace again. False when no output covered it.
pub(super) fn close(shell: &mut Shell) -> bool {
    let focused = shell.controller.workspaces().focused();
    let covered = focused.is_some_and(|ws| covering(shell, ws));
    if covered {
        shell.output.shown = None;
    }

    covered
}

/// Wires the row of the finished command `id` to open its output.
pub(crate) fn offer(call: ToolCall, ws: &str, id: &str, shell: &WeakEntity<Shell>) -> ToolCall {
    let (shell, ws, id) = (shell.clone(), ws.to_owned(), id.to_owned());

    call.on_press(TOOL_CALL_TOGGLE, move |_, window, cx| {
        let _gone = shell.update(cx, |shell, cx| open(shell, &ws, &id, window, cx));
    })
}

fn open(shell: &mut Shell, ws: &str, call: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    pending_side::dismiss(shell);
    if !shell.raise_diff(ws, cx) {
        return;
    }
    // the diff under the output takes no keys
    shell.diff.column.blur();
    shell.focus_pane(window, cx);
    shell.output = OutputSide {
        shown: Some(Shown {
            ws: ws.to_owned(),
            call: call.to_owned(),
            everything: None,
        }),
        ..OutputSide::default()
    };
    cx.notify();
}

/// ctrl+o opens the newest command's output and closes it again; escape closes it. Only while the SDK
/// view is where the keys go, so a terminal or editor keeps both.
pub(super) fn key(
    shell: &mut Shell,
    key: &Key,
    keystroke: &gpui::Keystroke,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    let toggle = keystroke.modifiers.control && keystroke.key == "o";
    let escape = !keystroke.modifiers.modified() && key.name == "escape";
    if !toggle && !escape {
        return false;
    }
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return false;
    };
    let ours = shell.sdk.shows(&ws)
        && (shell.window.focus.is_focused(window) || sdk_view::typing(shell, &ws, window, cx));
    if !ours {
        return false;
    }
    if close(shell) {
        cx.notify();
        return true;
    }
    let last = toggle
        .then(|| shell.sdk.thread(&ws)?.last_command())
        .flatten();
    let Some(call) = last else {
        return false;
    };
    open(shell, &ws, &call, window, cx);

    true
}

fn show(shell: &mut Shell, everything: bool, cx: &mut Context<'_, Shell>) {
    if let Some(shown) = shell.output.shown.as_mut() {
        shown.everything = Some(everything);
        shell.output.scroll = UniformListScrollHandle::default();
        cx.notify();
    }
}

/// obd answers only once the check ends, so the wait is off the event thread.
fn run_again(shell: &mut Shell, ws: &str, command: &str, cx: &Context<'_, Shell>) {
    let call = ActionCall::check_again(ws, command);
    let pending = match shell.reach.actions.prepare(&call) {
        Ok(pending) => pending.within(CHECK_LIMIT),
        Err(why) => {
            shell.report(why);
            return;
        }
    };
    shell.reports.notice = Some("Queued the check".to_owned());

    cx.spawn(async move |this, cx| {
        let sent = cx
            .background_executor()
            .spawn(async move { pending.send() })
            .await;
        let Err(why) = sent else { return };
        this.update(cx, |shell, cx| {
            shell.report(why);
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

/// The command `Run again` queues. A failed call counts only once the check reports the failure, so
/// a refused call is never run.
pub(crate) fn rerun(command: &str, failed: bool, text: &str) -> Option<String> {
    let command = command.trim();
    let ran = !failed
        || text
            .lines()
            .any(|line| line.starts_with("overbridge check failed ["));
    let plain = !command.contains(char::is_control) && ob_action::check_words(command).is_some();

    (ran && plain).then(|| command.to_owned())
}

fn header(output: Output, theme: &Theme, shell: WeakEntity<Shell>) -> Div {
    let ink = |token| paint(theme, Some(token));
    let close_button = IconButton::new("output-close", Lucide::Close, "Back to the diff", theme)
        .on_press(OUTPUT_CLOSE, move |_, _, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                shell.output.shown = None;
                cx.notify();
            });
        });
    let status = if output.failed {
        Token::StatusFailed
    } else {
        Token::InkMuted
    };

    bar()
        .border_b_1()
        .border_color(ink(Token::Line))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .typeset(text::CODE)
                .text_color(ink(Token::InkBright))
                .child(output.command),
        )
        .child(
            div()
                .flex_none()
                .typeset(text::READOUT)
                .text_color(ink(status))
                .child(output.status),
        )
        .child(close_button)
}

fn bar() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .min_h(px(f32::from(size::PANE_HEADER)))
        .px(px(f32::from(space::S12)))
}

/// A line's number, its words and whether it reports an error.
type Line = (usize, String, bool);

fn line_row((number, line, error): &Line, theme: &Theme) -> Div {
    let ink = |token| paint(theme, Some(token));
    let words = if *error {
        Token::StatusFailed
    } else {
        Token::InkBright
    };

    div()
        .flex()
        .gap(px(f32::from(space::S12)))
        .px(px(f32::from(space::S12)))
        .typeset(text::CODE)
        .font_features(FontFeatures::disable_ligatures())
        .whitespace_nowrap()
        .child(
            div()
                .flex_none()
                .w(px(f32::from(size::VERB_COLUMN)))
                .text_color(ink(Token::InkMuted))
                .child(number.to_string()),
        )
        .child(div().text_color(ink(words)).child(line.clone()))
}

/// Only the lines on screen are drawn.
fn body(rows: Vec<Line>, theme: Theme, scroll: &UniformListScrollHandle) -> UniformList {
    let count = rows.len();

    uniform_list("output-lines", count, move |range, _, _| {
        rows.iter()
            .skip(range.start)
            .take(range.len())
            .map(|line| line_row(line, &theme))
            .collect()
    })
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .track_scroll(scroll)
    .flex_1()
}

/// Errors or Everything, while some line reports one.
fn views(errors: bool, theme: &Theme, shell: &WeakEntity<Shell>) -> [Button; 2] {
    [
        ("output-errors", "Errors", OUTPUT_ERRORS, false),
        ("output-everything", "Everything", OUTPUT_EVERYTHING, true),
    ]
    .map(|(id, label, control, everything)| {
        let shell = shell.clone();
        let variant = if everything == errors {
            Variant::Ghost
        } else {
            Variant::Secondary
        };
        Button::new(id, label, theme)
            .variant(variant)
            .in_bar()
            .on_press(control, move |_, _, cx| {
                let _gone = shell.update(cx, |shell, cx| show(shell, everything, cx));
            })
    })
}

fn again(ws: String, command: String, theme: &Theme, shell: WeakEntity<Shell>) -> Button {
    Button::new("output-run-again", "Run again", theme)
        .in_bar()
        .on_press(OUTPUT_RUN_AGAIN, move |_, _, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                run_again(shell, &ws, &command, cx);
                cx.notify();
            });
        })
}

/// The pane, while `covering`.
pub(super) fn area(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let shown = shell.output.shown.as_ref().filter(|shown| shown.ws == ws)?;
    let output = output_of(shell, ws, &shown.call)?;
    let theme = shell.launched.theme.clone();
    let weak = cx.weak_entity();

    let lines: Vec<&str> = output.text.lines().collect();
    let from = first_shown(&lines, output.failed, shown.everything);
    let has_errors = errors_from(&lines).is_some();
    let skipped = from.unwrap_or_default();
    let copied = lines.get(skipped..).unwrap_or_default().join("\n");
    let rows: Vec<Line> = (1..)
        .zip(&lines)
        .skip(skipped)
        .map(|(number, line)| {
            let cut = line.chars().take(LINE_CHARS).collect();
            (number, cut, is_error(line))
        })
        .collect();

    let copy = Button::new("output-copy", "Copy", &theme)
        .in_bar()
        .on_press(OUTPUT_COPY, move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
        });
    let rerun = output
        .rerun
        .clone()
        .map(|command| again(ws.to_owned(), command, &theme, weak.clone()));
    let switch = has_errors.then(|| views(from.is_some(), &theme, &weak));
    let footer = bar()
        .border_t_1()
        .border_color(paint(&theme, Some(Token::Line)))
        .children(switch.into_iter().flatten())
        .child(div().flex_1())
        .child(copy)
        .children(rerun);
    let body = body(rows, theme.clone(), &shell.output.scroll);

    Some(
        div()
            .id("output-pane")
            .debug_selector(|| "output-pane".to_owned())
            .size_full()
            .flex()
            .flex_col()
            .child(header(output, &theme, weak))
            .child(body)
            .child(footer)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_failed_command_opens_on_its_errors_until_everything_is_asked_for() {
        let failed = ["a", "b", "error: no", "c"];
        let clean = ["a", "b"];
        // (case, lines, failed, pick, first line of the errors view)
        let cases = [
            ("failed", &failed[..], true, None, Some(1)),
            ("failed, everything", &failed[..], true, Some(true), None),
            ("passed", &failed[..], false, None, None),
            ("passed, errors", &failed[..], false, Some(false), Some(1)),
            ("no error line", &clean[..], true, None, None),
        ];

        for (case, lines, failed, pick, from) in cases {
            assert_eq!(first_shown(lines, failed, pick), from, "{case}");
        }
    }

    #[test]
    fn only_a_plain_check_that_ran_can_run_again() {
        const CHECK: &str = "overbridge check app -- make test";
        let rows = [
            (CHECK, false, "", true),
            (CHECK, true, "boom\noverbridge check failed [test]", true),
            (CHECK, true, "Permission denied for Bash", false),
            ("make test", false, "", false),
            ("overbridge check app -- a\nrm b", false, "", false),
        ];

        for (command, failed, text, offered) in rows {
            assert_eq!(rerun(command, failed, text).is_some(), offered, "{command}");
        }
    }
}
