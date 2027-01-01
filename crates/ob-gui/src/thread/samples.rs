use gpui::{
    AnyElement, App, Entity, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::input::TextareaState;
use ob_gui_api::Theme;
use ob_gui_api::control_ids::{COMPOSER_AGENT, COMPOSER_PERMISSION, ControlId, GALLERY};
use ob_gui_api::metrics::size;

use super::approval_prompt::{ApprovalPrompt, Ask};
use super::composer::{Composer, Picker};
use super::message::{Author, Message};
use super::plan_list::{PlanList, Step, StepState};
use super::tool_call::{Outcome, ToolCall};
use super::turn::TurnLines;
use crate::controls::select::Select;

/// At the width a transcript gives it.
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

fn call(
    id: &'static str,
    verb: &'static str,
    [reason, argument]: [&'static str; 2],
    outcome: Outcome,
    theme: &Theme,
) -> ToolCall {
    ToolCall::new(id, verb, argument, outcome, theme)
        .reason(reason)
        .on_press(GALLERY, |_, _, _| {})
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
            .on_diff(|_, _, _| {})
            .on_edit(|_, _, _| {})
            .on_web(|_, _, _| {}),
        ),
        wide(
            TurnLines::new(
                "gallery-turn",
                (
                    "Fix the retry",
                    "Added backoff with jitter; one case still fails.",
                ),
                theme,
                |_, _| {},
            )
            .outcome("4 calls \u{b7} +57 \u{2212}11", "1 failed"),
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

fn plan(states: &[(&'static str, StepState, Option<&'static str>)]) -> Vec<Step> {
    states
        .iter()
        .map(|&(label, state, note)| Step {
            label: label.into(),
            state,
            note: note.map(Into::into),
        })
        .collect()
}

pub(crate) fn plan_lists(theme: &Theme) -> Vec<AnyElement> {
    use StepState::{Current, Done, NeedsYou, Todo};
    let working = [
        ("Find the 429 handling", Done, None),
        ("Add backoff with jitter", Done, None),
        ("Honour the Retry-After header", Current, None),
        ("Test the 429 path", Todo, None),
        ("Update the changelog", Todo, None),
    ];
    let asking = [
        ("Rotate the staging key", NeedsYou, Some("waiting for you")),
        ("Check both tokens", Todo, None),
    ];
    let finished = [("Find the 429 handling", Done, None)];
    let narrow = |part: PlanList| {
        div()
            .w(px(f32::from(size::DIFF_PANEL)))
            .child(part)
            .into_any_element()
    };
    vec![
        narrow(PlanList::new(plan(&working), theme)),
        narrow(PlanList::new(plan(&asking), theme)),
        narrow(PlanList::new(plan(&finished), theme)),
        narrow(PlanList::new(plan(&working), theme).collapsed(true)),
        narrow(PlanList::new(Vec::new(), theme)),
    ]
}

pub(crate) fn approval_prompts(theme: &Theme) -> Vec<AnyElement> {
    let prompt = |id: &'static str, ask| {
        ApprovalPrompt::new(id, "Claude Code", ask, "navcom/fix-retry-backoff", theme)
            .on_decide(|_, _, _| {})
    };
    let long = format!(
        "./scripts/rotate-staging.sh --overlap 24h \\\n  --keys {} && echo done",
        "session-key-0123456789,".repeat(6)
    );
    vec![
        wide(
            prompt(
                "gallery-approval",
                Ask::Command("cargo test -p planner -- --nocapture".into()),
            )
            .reason("The overlap window only shows up against a real key pair."),
        ),
        wide(prompt("gallery-approval-long", Ask::Command(long.into()))),
        wide(
            prompt(
                "gallery-approval-files",
                Ask::Files(vec!["src/planner.rs".into(), "CHANGELOG.md".into()]),
            )
            .answered("You denied it with a note."),
        ),
    ]
}

#[derive(IntoElement)]
struct ComposerSample {
    id: &'static str,
    theme: Theme,
}

fn sample_input(id: &str, window: &mut Window, cx: &mut App) -> Entity<TextareaState> {
    let input = Composer::input(window, cx);
    if id == "gallery-composer-draft" {
        input.update(cx, |input, cx| {
            input.set_value("Also cover the 503 path.\nKeep the cap.", window, cx);
        });
    }
    input
}

fn picker(
    (id, control): (SharedString, ControlId),
    options: &[&'static str],
    window: &mut Window,
    cx: &mut App,
) -> Picker {
    let options: Vec<SharedString> = options.iter().map(|&option| option.into()).collect();
    let state = window
        .use_keyed_state(id, cx, |window, cx| {
            Select::state(control, &options, 0, window, cx)
        })
        .read(cx)
        .clone();
    Picker { state, options }
}

impl RenderOnce for ComposerSample {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let input = window
            .use_keyed_state(id, cx, |window, cx| sample_input(id, window, cx))
            .read(cx)
            .clone();
        let agent = picker(
            (format!("{id}-agent").into(), COMPOSER_AGENT),
            &["Claude Code", "Codex"],
            window,
            cx,
        );
        let permission = picker(
            (format!("{id}-permission").into(), COMPOSER_PERMISSION),
            &["Ask before edits", "Edit freely", "Plan first"],
            window,
            cx,
        );
        let composer = Composer::new(id, &input, permission, &self.theme)
            .agent(agent)
            .attachable()
            .branch("navcom/fix-retry-backoff")
            .on_action(|_, _, _| {});
        wide(match id {
            "gallery-composer-focused" => composer.show_focus(true),
            "gallery-composer-running" => composer.running(true),
            "gallery-composer-queued" => composer
                .running(true)
                .queued("Then add a changelog line for the retry change"),
            _ => composer,
        })
    }
}

pub(crate) fn composers(theme: &Theme) -> Vec<AnyElement> {
    [
        "gallery-composer-empty",
        "gallery-composer-draft",
        "gallery-composer-focused",
        "gallery-composer-running",
        "gallery-composer-queued",
    ]
    .map(|id| {
        let theme = theme.clone();
        ComposerSample { id, theme }.into_any_element()
    })
    .into()
}
