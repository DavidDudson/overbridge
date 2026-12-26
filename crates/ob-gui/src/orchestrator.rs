use gpui::{AnyElement, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{ContextUse, Theme, Token};
use ob_proto::gui::Agent;

use crate::agent_heading::context_fact;
use crate::agent_picker;
use crate::fonts::Typeset as _;
use crate::pane_frame::PaneFrame;

const HEADING: &str = "Orchestrator";
const ROLE: &str = "Hands out work. It never edits code.";

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    model: Option<String>,
    context: Option<ContextUse>,
}

impl Facts {
    pub(crate) fn apply(&mut self, body: &str) -> bool {
        let Ok(agent) = serde_json::from_str::<Agent>(body) else {
            return false;
        };
        let read = Self {
            model: agent
                .settings
                .map(|settings| agent_picker::picker(&settings, None).words()),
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
    agents: AnyElement,
    agents_width: f32,
    keyboard: bool,
    facts: &Facts,
) -> AnyElement {
    let model = facts.model.clone().map(|words| {
        div()
            .flex_none()
            .typeset(text::LABEL)
            .text_color(rgb(theme.color(Token::InkMuted).hex()))
            .child(words)
    });
    let context = facts.context.map(|context| context_fact(theme, context));

    let header = div()
        .flex()
        .w_full()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .child(
            div()
                .typeset(text::TITLE)
                .text_color(rgb(theme.color(Token::InkBright).hex()))
                .child(HEADING),
        )
        .child(
            div()
                .text_color(rgb(theme.color(Token::InkMuted).hex()))
                .child(ROLE),
        )
        .child(div().flex_1())
        .children(model)
        .children(context);

    div()
        .size_full()
        .flex()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(PaneFrame::new(theme, header, content).keyboard(keyboard)),
        )
        .child(
            div()
                .w(px(agents_width))
                .flex_none()
                .min_h_0()
                .child(agents),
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
        assert_eq!(
            facts,
            Facts {
                model: Some("Opus, High".to_owned()),
                context: Some(ContextUse {
                    pct: 31,
                    compacted: false
                }),
            }
        );
    }
}
