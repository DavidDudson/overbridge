//! "Start agent" on a workspace whose agent pane has no session: the server starts it, then the pane attaches.

use std::collections::HashMap;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, div, px, rgb,
};
use ob_gui_api::control_ids::AGENT_START;
use ob_gui_api::metrics::space;
use ob_gui_api::{Theme, Token};

use super::{PAD, Shell, agent_start_glue};
use crate::controls::button::{Button, Variant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Start {
    Starting,
    Failed(String),
}

/// The starts in flight or failed, by workspace.
#[derive(Debug, Default)]
pub(super) struct AgentStarts(HashMap<String, Start>);

/// What the empty agent pane says.
#[derive(Debug, PartialEq, Eq)]
struct Face<'a> {
    title: &'static str,
    detail: Option<&'a str>,
    button: bool,
}

impl AgentStarts {
    /// False while one is already in flight for `ws`.
    pub(super) fn begin(&mut self, ws: &str) -> bool {
        if self.0.get(ws) == Some(&Start::Starting) {
            return false;
        }
        self.0.insert(ws.to_owned(), Start::Starting);

        true
    }

    /// True when the agent started, so its pane can attach.
    pub(super) fn finish(&mut self, ws: &str, answer: Result<(), String>) -> bool {
        match answer {
            Ok(()) => {
                self.0.remove(ws);
                true
            }
            Err(why) => {
                self.0.insert(ws.to_owned(), Start::Failed(why));
                false
            }
        }
    }
}

fn face(start: Option<&Start>) -> Face<'_> {
    match start {
        None => Face {
            title: "No agent is running",
            detail: None,
            button: true,
        },
        Some(Start::Starting) => Face {
            title: "Starting the agent\u{2026}",
            detail: None,
            button: false,
        },
        Some(Start::Failed(why)) => Face {
            title: "The agent did not start",
            detail: Some(why),
            button: true,
        },
    }
}

pub(super) fn empty_pane(
    starts: &AgentStarts,
    theme: &Theme,
    ws: &str,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let face = face(starts.0.get(ws));
    let colour = |token| rgb(theme.color(token).hex());
    let button = face.button.then(|| {
        let weak = cx.weak_entity();
        let ws = ws.to_owned();
        Button::new("start-agent", "Start agent", theme)
            .variant(Variant::Primary)
            .on_press(AGENT_START, move |_, _, cx| {
                let _gone = weak.update(cx, |shell, cx| agent_start_glue::start(shell, &ws, cx));
            })
    });

    div()
        .p(px(PAD))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .text_color(colour(Token::InkMuted))
        .child(face.title)
        .children(face.detail.map(|why| {
            div()
                .text_color(colour(Token::StatusFailed))
                .child(why.to_owned())
        }))
        .children(button.map(|button| div().debug_selector(|| "start-agent".into()).child(button)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{AgentStarts, Start, face};

    #[test]
    fn the_empty_pane_offers_a_start_unless_one_runs() {
        let failed = Start::Failed("no workspace w9".to_owned());
        let cases = [
            (None, ("No agent is running", None, true)),
            (
                Some(&Start::Starting),
                ("Starting the agent\u{2026}", None, false),
            ),
            (
                Some(&failed),
                ("The agent did not start", Some("no workspace w9"), true),
            ),
        ];

        for (start, want) in cases {
            let got = face(start);

            assert_eq!((got.title, got.detail, got.button), want);
        }
    }

    #[test]
    fn one_start_runs_at_a_time_and_a_failed_one_can_be_retried() {
        let mut starts = AgentStarts::default();

        assert_eq!((starts.begin("ws1"), starts.begin("ws1")), (true, false));
        assert!(!starts.finish("ws1", Err("no workspace".to_owned())));
        assert!(starts.begin("ws1"));
        assert!(starts.finish("ws1", Ok(())));
        assert_eq!(starts.0.get("ws1"), None);
    }
}
