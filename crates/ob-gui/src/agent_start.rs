//! "Start agent" on a workspace whose agent pane has no session: the server starts it, then the pane attaches.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, div, px, rgb,
};
use ob_gui_api::Token;
use ob_gui_api::control_ids::AGENT_START;
use ob_gui_api::metrics::space;

use super::{PAD, PaneKind, Shell, session_id};
use crate::agent_attach;
use crate::controls::button::{Button, Variant};

/// A workspace's first launch can take the server this long.
const LIMIT: Duration = Duration::from_secs(35);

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

pub(super) fn empty_pane(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let face = face(shell.agent_starts.0.get(ws));
    let colour = |token| rgb(shell.theme.color(token).hex());
    let button = face.button.then(|| {
        let weak = cx.weak_entity();
        let ws = ws.to_owned();
        Button::new("start-agent", "Start agent", &shell.theme)
            .variant(Variant::Primary)
            .on_press(AGENT_START, move |_, _, cx| {
                let _gone = weak.update(cx, |shell, cx| start(shell, &ws, cx));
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

pub(super) fn start(shell: &mut Shell, ws: &str, cx: &mut Context<'_, Shell>) {
    let Some(daemon) = shell
        .reach
        .daemon
        .as_ref()
        .map(|daemon| daemon.within(LIMIT))
    else {
        return;
    };
    if shell.agent_starts.0.get(ws) == Some(&Start::Starting) {
        return;
    }
    shell.agent_starts.0.insert(ws.to_owned(), Start::Starting);
    let ws = ws.to_owned();
    cx.spawn(async move |this, cx| {
        let asked = ws.clone();
        let answer = cx
            .background_executor()
            .spawn(async move { agent_attach::resume(&daemon, &asked) })
            .await;
        this.update(cx, |shell, cx| {
            match answer {
                Ok(_) => {
                    shell.agent_starts.0.remove(&ws);
                    shell.terminals.close(&session_id(&ws, PaneKind::Claude));
                    shell.terminals.ensure(&ws, PaneKind::Claude, cx);
                }
                Err(why) => {
                    shell.agent_starts.0.insert(ws.clone(), Start::Failed(why));
                }
            }
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
    cx.notify();
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Start, face};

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
}
