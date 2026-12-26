use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _, div, px,
};
use ob_gui_api::metrics::space;
use ob_gui_api::{ContextUse, Theme};
use ob_proto::gui::{Agent, AgentSettings, AgentState};

use crate::agent_heading::context_fact;
use crate::pane_frame::PaneFrame;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    settings: Option<AgentSettings>,
    context: Option<ContextUse>,
    waits: Option<String>,
}

impl Facts {
    /// Why the orchestrator waits on you, when it does; read without the chat thread.
    pub(crate) fn waits(&self) -> Option<&str> {
        self.waits.as_deref()
    }

    pub(crate) const fn settings(&self) -> Option<&AgentSettings> {
        self.settings.as_ref()
    }

    pub(crate) fn apply(&mut self, body: &str) -> bool {
        let Ok(agent) = serde_json::from_str::<Agent>(body) else {
            return false;
        };
        let waits = (agent.agent.state == AgentState::Waiting).then(|| {
            agent
                .agent
                .reason
                .unwrap_or_else(|| "Waiting for you".to_owned())
        });
        let read = Self {
            waits,
            settings: agent.settings,
            context: agent.context.map(|found| ContextUse {
                pct: found.pct,
                compacted: found.compacted,
            }),
        };
        let changed = *self != read;
        *self = read;

        changed
    }
}

pub(crate) fn screen(
    theme: &Theme,
    content: AnyElement,
    keyboard: bool,
    facts: &Facts,
    picker: Option<AnyElement>,
) -> AnyElement {
    let gauge = facts.context.map(|used| context_fact(theme, used));

    let header = div()
        .flex()
        .w_full()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .child(div().flex_1())
        .children(gauge)
        .children(picker);

    div()
        .size_full()
        .flex()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .debug_selector(|| "orchestrator-pane".to_owned())
                .child(PaneFrame::new(theme, header, content).keyboard(keyboard)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_read_gives_the_model_effort_and_context_and_redraws_only_on_a_change() {
        let body = r#"{"ws":"@root","agent":{"state":"idle"},"settings":{"model":{"value":"opus","source":"role"},"effort":{"value":"high","source":"role"}},"context":{"pct":31,"compacted":false}}"#;
        let mut facts = Facts::default();

        let changes = [facts.apply(body), facts.apply(body), facts.apply("{}")];

        assert_eq!(changes, [true, false, false]);
        let model = facts
            .settings()
            .and_then(|found| found.model.value.as_deref());
        assert_eq!(
            (model, facts.context, facts.waits()),
            (
                Some("opus"),
                Some(ContextUse {
                    pct: 31,
                    compacted: false
                }),
                None
            )
        );
    }

    #[test]
    fn a_waiting_orchestrator_says_why_without_the_thread() {
        let mut facts = Facts::default();

        facts.apply(r#"{"ws":"@root","agent":{"state":"waiting","reason":"permission"}}"#);

        assert_eq!(facts.waits(), Some("permission"));
    }
}
