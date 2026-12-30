//! The Claude panel beside the review diff: the selected review workspace's own agent session. It attaches only to a
//! session that already runs, so moving down the list starts no agent; obd starts one on the panel's button.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, px, rgb,
};
use ob_gui_api::Token;
use ob_gui_api::metrics::space;

use super::{PaneKind, Shell, agent_start, session_id};
use crate::layout::{layout, review_agent_width};
use crate::pane_frame::PaneFrame;

/// The session check of the workspace the panel shows.
#[derive(Debug, PartialEq, Eq)]
struct Look {
    ws: String,
    in_flight: bool,
    stale: bool,
    answered: bool,
}

#[derive(Debug, Default)]
pub(super) struct ReviewAgent {
    look: Option<Look>,
    /// The panel's width in the last frame; 0 while none is drawn.
    pub(super) width: f32,
}

impl ReviewAgent {
    /// Whether to ask now if `ws` has a session. One check is in flight per workspace.
    fn due(&mut self, ws: &str) -> bool {
        match &mut self.look {
            Some(look) if look.ws == ws => {
                let due = look.stale && !look.in_flight;
                if due {
                    (look.in_flight, look.stale) = (true, false);
                }
                due
            }
            Some(_) | None => {
                self.look = Some(Look {
                    ws: ws.to_owned(),
                    in_flight: true,
                    stale: false,
                    answered: false,
                });
                true
            }
        }
    }

    /// The server said something changed, maybe a session starting or ending.
    const fn changed(&mut self) {
        if let Some(look) = &mut self.look {
            look.stale = true;
        }
    }

    /// False for an answer about a workspace the panel has left.
    fn answer(&mut self, ws: &str) -> bool {
        let Some(look) = self.look.as_mut().filter(|look| look.ws == ws) else {
            return false;
        };
        (look.in_flight, look.answered) = (false, true);
        true
    }

    pub(super) fn answered(&self) -> bool {
        self.look.as_ref().is_some_and(|look| look.answered)
    }

    /// The workspace whose panel is on screen.
    pub(super) fn shown(&self) -> Option<&str> {
        (self.width > 0.0)
            .then(|| self.look.as_ref().map(|look| look.ws.as_str()))
            .flatten()
    }
}

/// Sizes the panel for this frame, before the diff is sized around it. Returns the workspace it shows: none
/// without a review workspace, or in a window that cannot hold both.
pub(super) fn place(this: &mut Shell, window: &Window, cx: &Context<'_, Shell>) -> Option<String> {
    let total = f32::from(window.viewport_size().width);
    let sidebar = layout(
        total,
        this.section.list_width,
        this.controller.column_shown(),
    )
    .sidebar;
    let found = this
        .tabs
        .prs()
        .review_workspace()
        .map(str::to_owned)
        .zip(review_agent_width(total - sidebar));
    this.reviews.agent.width = found.as_ref().map_or(0.0, |(_, width)| *width);
    let ws = found.map(|(ws, _)| ws);
    if let Some(ws) = &ws {
        look(this, ws, cx);
    }
    ws
}

/// Asks again about the panel on screen.
pub(super) fn changed(this: &mut Shell, cx: &Context<'_, Shell>) {
    this.reviews.agent.changed();
    if let Some(ws) = this.reviews.agent.shown().map(str::to_owned) {
        look(this, &ws, cx);
    }
}

fn look(this: &mut Shell, ws: &str, cx: &Context<'_, Shell>) {
    if !this.reviews.agent.due(ws) {
        return;
    }
    let check = this.terminals.running_check(ws);
    let ws = ws.to_owned();
    cx.spawn(async move |this, cx| {
        let running = cx.background_executor().spawn(async move { check() }).await;
        this.update(cx, |shell, cx| found(shell, &ws, running, cx))
            .unwrap_or_default();
    })
    .detach();
}

fn found(this: &mut Shell, ws: &str, running: bool, cx: &mut Context<'_, Shell>) {
    if !this.reviews.agent.answer(ws) {
        return;
    }
    if running {
        let focus = this
            .terminals
            .focus_handle(&session_id(ws, PaneKind::Claude), cx);
        if this.terminals.replace_agent(ws, cx) {
            this.replaced = focus;
        } else {
            this.terminals.ensure(ws, PaneKind::Claude, cx);
        }
    }
    cx.notify();
    // a change that landed while this check ran
    look(this, ws, cx);
}

/// `main` with the panel of `ws` to its right.
pub(super) fn beside(
    this: &mut Shell,
    ws: Option<String>,
    main: AnyElement,
    window: &Window,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let Some(ws) = ws else {
        this.terminals.hide_all();
        return main;
    };
    let id = session_id(&ws, PaneKind::Claude);
    let keyboard = this
        .terminals
        .focus_handle(&id, cx)
        .is_some_and(|handle| handle.contains_focused(window, cx));
    let content = panel_content(this, &ws, &id, cx);
    let header = div()
        .flex()
        .w_full()
        .gap(px(f32::from(space::S8)))
        .child("Claude")
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(rgb(this.theme.color(Token::InkMuted).hex()))
                .child(ws),
        );

    div()
        .size_full()
        .flex()
        .child(div().flex_1().min_w_0().h_full().child(main))
        .child(
            div()
                .w(px(this.reviews.agent.width))
                .flex_none()
                .h_full()
                .border_l_1()
                .border_color(rgb(this.theme.color(Token::Line).hex()))
                .debug_selector(|| "review-agent".to_owned())
                .child(PaneFrame::new(&this.theme, header, content).keyboard(keyboard)),
        )
        .into_any_element()
}

fn panel_content(this: &mut Shell, ws: &str, id: &str, cx: &Context<'_, Shell>) -> AnyElement {
    if this.terminals.has(id)
        && let Ok(view) = this.terminals.view(id)
    {
        return view;
    }
    this.terminals.hide_all();
    if this.reviews.agent.answered() {
        return agent_start::empty_pane(this, ws, cx);
    }
    div()
        .p(px(f32::from(space::S8)))
        .text_color(rgb(this.theme.color(Token::InkMuted).hex()))
        .child("Looking for the agent\u{2026}")
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::ReviewAgent;

    #[test]
    fn a_workspace_is_asked_about_once_until_something_changes() {
        let mut agent = ReviewAgent::default();

        let first = (agent.due("w1"), agent.due("w1"), agent.answered());
        agent.changed();
        let in_flight = agent.due("w1");
        let answer = (agent.answer("w1"), agent.due("w1"), agent.answered());
        let moved = (agent.due("w2"), agent.answer("w1"), agent.answered());

        assert_eq!(first, (true, false, false));
        assert!(!in_flight, "one check at a time");
        assert_eq!(answer, (true, true, true), "the change asks again");
        assert_eq!(moved, (true, false, false), "a late answer is dropped");
    }
}
