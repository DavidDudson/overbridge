use std::rc::Rc;

use gpui::{
    AnyElement, FontWeight, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb,
};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Claim, ContextUse, Face, TaskTally, Theme, Token};
use ob_gui_views::{UsageChip, UsageDetail, usage_chips, usage_detail};
use ob_proto::gui::perf::{ProcKind, Procs};
use ob_proto::gui::{Agent, AgentSettings};

use crate::agent_usage_view::{OnUsage, UsageChips};
use crate::context_gauge::hot;
use crate::context_ring::ContextRing;
use crate::fonts::Typeset as _;

const AGENT: &str = "Claude Code";

#[derive(Debug, Default, PartialEq)]
struct Running {
    chips: Vec<UsageChip>,
    /// Only while the popover is open, so a closed one never redraws for it.
    detail: Option<UsageDetail>,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Heading {
    branch: Option<String>,
    running: Running,
    context: Option<ContextUse>,
    counts: Counts,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Counts {
    tasks: Option<String>,
    unread: Option<String>,
}

impl Counts {
    fn of(face: &Face) -> Self {
        Self {
            tasks: face
                .task_tally
                .map(|TaskTally { done, total }| format!("tasks {done}/{total}")),
            unread: (face.inbox > 0).then(|| format!("{} unread", face.inbox)),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct AgentHeading {
    procs: Option<Procs>,
    settings: Option<(String, AgentSettings)>,
}

impl AgentHeading {
    pub(crate) fn apply_agent(&mut self, body: &str) -> bool {
        let Ok(agent) = serde_json::from_str::<Agent>(body) else {
            return false;
        };
        let read = agent.settings.map(|settings| (agent.ws, settings));
        let changed = self.settings != read;
        self.settings = read;

        changed
    }

    pub(crate) fn settings(&self, ws: &str) -> Option<&AgentSettings> {
        self.settings
            .as_ref()
            .filter(|(read, _)| read == ws)
            .map(|(_, settings)| settings)
    }

    pub(crate) fn apply(&mut self, body: &str, shown: Option<&str>, open: bool) -> bool {
        let Ok(procs) = serde_json::from_str::<Procs>(body) else {
            return false;
        };
        let before = shown.map(|ws| self.running(ws, open));
        self.procs = Some(procs);

        before != shown.map(|ws| self.running(ws, open))
    }

    pub(crate) fn forget(&mut self, shown: Option<&str>, open: bool) -> bool {
        let before = shown.map(|ws| self.running(ws, open));
        self.procs = None;

        before != shown.map(|ws| self.running(ws, open))
    }

    pub(crate) fn has_chips(&self, ws: &str) -> bool {
        !self.running(ws, false).chips.is_empty()
    }

    pub(crate) fn of(
        &self,
        ws: &str,
        claims: &[Claim],
        face: Option<&Face>,
        open: bool,
    ) -> Heading {
        Heading {
            branch: branch(claims),
            running: self.running(ws, open),
            context: face.and_then(|face| face.context),
            counts: face.map_or_else(Counts::default, Counts::of),
        }
    }

    fn running(&self, ws: &str, open: bool) -> Running {
        let group = self
            .procs
            .as_ref()
            .filter(|procs| procs.at.is_some())
            .and_then(|procs| {
                procs
                    .groups
                    .iter()
                    .find(|group| group.kind == ProcKind::Workspace && group.name == ws)
            });

        group.map_or_else(Running::default, |group| Running {
            chips: usage_chips(group),
            detail: open.then(|| usage_detail(group)),
        })
    }
}

fn branch(claims: &[Claim]) -> Option<String> {
    let mut branches = claims.iter().filter_map(|claim| claim.branch.as_deref());
    let first = branches.next()?;

    Some(match branches.count() {
        0 => first.to_owned(),
        more => format!("{first} +{more}"),
    })
}

fn percent(context: ContextUse) -> String {
    let mark = if context.compacted { " \u{21bb}" } else { "" };

    format!("{}%{mark}", context.pct)
}

pub(crate) fn context_fact(theme: &Theme, context: ContextUse) -> AnyElement {
    let token = if hot(context.pct, 100) {
        Token::StatusAttention
    } else {
        Token::InkMuted
    };

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .typeset(text::LABEL)
        .text_color(rgb(theme.color(token).hex()))
        .child(ContextRing::new(theme, context.pct, token))
        .child(percent(context))
        .into_any_element()
}

impl Heading {
    pub(crate) fn element(
        self,
        theme: &Theme,
        picker: Option<AnyElement>,
        on_usage: &OnUsage,
    ) -> AnyElement {
        let muted = rgb(theme.color(Token::InkMuted).hex());
        let Running { chips, detail } = self.running;
        let chips = (!chips.is_empty())
            .then(|| UsageChips::new(chips, detail, theme.clone(), Rc::clone(on_usage)));
        let context = self.context.map(|context| context_fact(theme, context));
        let count = |words: String| div().min_w_0().truncate().text_color(muted).child(words);

        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(AGENT),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .children(self.branch),
            )
            .children(picker)
            .children(self.counts.tasks.map(count))
            .children(self.counts.unread.map(count))
            .children(chips)
            .children(context)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn procs(at: &str, cpu: &str, kb: u64) -> String {
        format!(
            r#"{{{at}"groups":[{{"name":"w1","kind":"workspace","urgent":false,"procs":3,"cpuPct":{cpu},"rssKb":{kb},"roots":[],"subagents":[],"series":[{{"cpuPct":{cpu},"rssKb":{kb}}}]}}]}}"#
        )
    }

    fn claim(branch: Option<&str>) -> Claim {
        Claim {
            repo: "app".to_owned(),
            branch: branch.map(str::to_owned),
            pr: None,
            ci: None,
            failing: Vec::new(),
            jobs: None,
            stack: Vec::new(),
            job_list: Vec::new(),
        }
    }

    fn texts(running: &Running) -> Vec<&str> {
        running
            .chips
            .iter()
            .map(|chip| chip.text.as_str())
            .collect()
    }

    #[test]
    fn the_heading_shows_the_shown_workspace_s_sample() {
        let cases = [
            (
                procs(r#""at":1,"#, "15", 2048),
                "w1",
                vec!["15%", "2M", "3"],
            ),
            (procs("", "15", 512), "w1", vec![]),
            (procs(r#""at":1,"#, "15", 512), "w2", vec![]),
        ];
        for (body, ws, want) in cases {
            let mut heading = AgentHeading::default();
            heading.apply(&body, Some(ws), false);

            assert_eq!(texts(&heading.of(ws, &[], None, false).running), want);
        }
    }

    #[test]
    fn a_sample_redraws_only_when_what_is_shown_changes() {
        let mut heading = AgentHeading::default();
        let sample = |at: &str, cpu: &str| procs(at, cpu, 512);

        let changes = [
            heading.apply(&sample(r#""at":1,"#, "15"), Some("w1"), false),
            heading.apply(&sample(r#""at":2,"#, "15.2"), Some("w1"), false),
            heading.apply(&sample(r#""at":3,"#, "41"), Some("w1"), false),
            heading.apply(&sample(r#""at":4,"#, "90"), Some("w2"), false),
            heading.apply("not json", Some("w1"), false),
        ];

        assert_eq!(changes, [true, false, true, false, false]);
        assert_eq!(
            [
                heading.forget(Some("w1"), false),
                heading.forget(Some("w1"), false)
            ],
            [true, false]
        );
    }

    #[test]
    fn a_compacted_context_is_marked() {
        let shown = [false, true].map(|compacted| percent(ContextUse { pct: 62, compacted }));

        assert_eq!(shown, ["62%", "62% \u{21bb}"]);
    }

    #[test]
    fn the_heading_counts_tasks_and_unread_messages() {
        let cases = [
            (None, 0, None, None),
            (Some((0, 2)), 1, Some("tasks 0/2"), Some("1 unread")),
            (Some((5, 5)), 12, Some("tasks 5/5"), Some("12 unread")),
        ];
        for (tally, inbox, tasks, unread) in cases {
            let face = Face {
                task_tally: tally.map(|(done, total)| TaskTally { done, total }),
                inbox,
                ..Face::default()
            };
            let heading = AgentHeading::default().of("w1", &[], Some(&face), false);

            assert_eq!(
                heading.counts,
                Counts {
                    tasks: tasks.map(str::to_owned),
                    unread: unread.map(str::to_owned),
                }
            );
        }
    }

    #[test]
    fn the_heading_names_the_branch_and_keeps_the_context() {
        let context = ContextUse {
            pct: 62,
            compacted: true,
        };
        let cases = [
            (vec![], None),
            (vec![claim(None)], None),
            (vec![claim(Some("fix/a"))], Some("fix/a")),
            (
                vec![claim(Some("fix/a")), claim(None), claim(Some("b"))],
                Some("fix/a +1"),
            ),
        ];
        for (claims, want) in cases {
            let face = Face {
                context: Some(context),
                ..Face::default()
            };
            let heading = AgentHeading::default().of("w1", &claims, Some(&face), false);

            assert_eq!(
                (heading.branch.as_deref(), heading.context),
                (want, Some(context))
            );
        }
    }
}
