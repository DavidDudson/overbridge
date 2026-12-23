//! The thread parts as the gallery shows them, in each of their states.

use gpui::{AnyElement, IntoElement, ParentElement as _, Styled as _, div, px};
use ob_gui_api::Theme;
use ob_gui_api::metrics::size;

use super::message::{Author, Message};
use super::tool_call::{Outcome, ToolCall};

/// A specimen at the width a transcript gives it.
fn wide(part: impl IntoElement) -> AnyElement {
    div()
        .w(px(f32::from(size::READING)))
        .child(part)
        .into_any_element()
}

pub(crate) fn messages(theme: &Theme) -> Vec<AnyElement> {
    vec![
        wide(Message::new(
            "gallery-message-you",
            Author::You,
            "3m",
            "The planner hammers the charts API when it gets a 429. Fix the retry.",
            theme,
        )),
        wide(Message::new(
            "gallery-message-agent",
            Author::Agent("Claude Code".into()),
            "2m",
            "The planner retried at once. I added backoff with jitter in `planner.rs`, capped at 30 \
             seconds, and it honours `Retry-After`. See [the header](https://example.test/retry).",
            theme,
        )),
    ]
}

/// A row that opens and closes.
fn call(
    id: &'static str,
    verb: &'static str,
    [reason, argument]: [&'static str; 2],
    outcome: Outcome,
    theme: &Theme,
) -> ToolCall {
    ToolCall::new(id, verb, argument, outcome, theme)
        .reason(reason)
        .on_toggle(|_, _, _| {})
}

pub(crate) fn tool_calls(theme: &Theme) -> Vec<AnyElement> {
    let mut calls = short_calls(theme);
    calls.extend(long_calls(theme));
    calls
}

fn short_calls(theme: &Theme) -> Vec<AnyElement> {
    vec![
        wide(call(
            "gallery-call-waiting",
            "run",
            ["Rotate the staging key", "./scripts/rotate-staging.sh"],
            Outcome::Waiting("Waiting for you".into()),
            theme,
        )),
        wide(call(
            "gallery-call-done",
            "read",
            ["See how rates load today", "3 files"],
            Outcome::Done(None),
            theme,
        )),
        wide(
            call(
                "gallery-call-edit",
                "edit",
                ["Key the cache by region", "retry.rs"],
                Outcome::Done(None),
                theme,
            )
            .changed(57, 11)
            .on_diff(|_, _, _| {}),
        ),
        wide(call(
            "gallery-call-passed",
            "run",
            ["Check old tokens still work", "cargo test -p auth"],
            Outcome::Passed("32 passed".into()),
            theme,
        )),
        wide(
            call(
                "gallery-call-failed",
                "run",
                ["Check the lint is gone", "cargo clippy"],
                Outcome::Failed("1 error".into()),
                theme,
            )
            .output("error[E0308]: mismatched types\n  --> src/planner.rs:61:24"),
        ),
        wide(
            call(
                "gallery-call-live",
                "run",
                ["Check paging past the last row", "cargo test -p audit"],
                Outcome::Live("1m04s".into()),
                theme,
            )
            .output("   Compiling audit v0.1.0\n     Running unittests")
            .on_stop(|_, _, _| {}),
        ),
    ]
}

fn long_calls(theme: &Theme) -> Vec<AnyElement> {
    let long = (1..=20)
        .map(|line| format!("test retry::case_{line} ... ok"))
        .collect::<Vec<_>>()
        .join("\n");
    vec![
        wide(
            call(
                "gallery-call-long",
                "run",
                ["Run the retry cases", "cargo test retry"],
                Outcome::Passed("20 passed".into()),
                theme,
            )
            .output(long.clone())
            .open(true)
            .on_show_all(|_, _, _| {}),
        ),
        wide(
            call(
                "gallery-call-all",
                "run",
                ["Show all of it", "cargo test retry"],
                Outcome::Passed("20 passed".into()),
                theme,
            )
            .output(long)
            .open(true)
            .all(true),
        ),
        wide(
            call(
                "gallery-call-agent",
                "agent",
                ["Find every caller of page()", "12 calls"],
                Outcome::Done(Some("7 callers".into())),
                theme,
            )
            .open(true)
            .nested(vec![
                call(
                    "gallery-call-nested",
                    "edit",
                    ["Read from the cursor", "query.rs"],
                    Outcome::Done(None),
                    theme,
                )
                .changed(31, 19),
            ]),
        ),
    ]
}
