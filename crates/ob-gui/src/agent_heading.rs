use gpui::{
    AnyElement, FontWeight, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb,
};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Claim, ContextUse, Face, TaskTally, Theme, Token};
use ob_gui_views::{cpu_text, memory_text};
use ob_proto::gui::perf::{PerfProcGroup, ProcKind, Procs};
use ob_proto::gui::{Agent, AgentSettings};

use crate::context_gauge::hot;
use crate::context_ring::ContextRing;
use crate::fonts::Typeset as _;

const AGENT: &str = "Claude Code";

#[derive(Debug, Default, PartialEq, Eq)]
struct Running {
    subagents: Option<String>,
    usage: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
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

    pub(crate) fn apply(&mut self, body: &str, shown: Option<&str>) -> bool {
        let Ok(procs) = serde_json::from_str::<Procs>(body) else {
            return false;
        };
        let before = shown.map(|ws| self.running(ws));
        self.procs = Some(procs);

        before != shown.map(|ws| self.running(ws))
    }

    pub(crate) fn forget(&mut self, shown: Option<&str>) -> bool {
        let before = shown.map(|ws| self.running(ws));
        self.procs = None;

        before != shown.map(|ws| self.running(ws))
    }

    pub(crate) fn of(&self, ws: &str, claims: &[Claim], face: Option<&Face>) -> Heading {
        Heading {
            branch: branch(claims),
            running: self.running(ws),
            context: face.and_then(|face| face.context),
            counts: face.map_or_else(Counts::default, Counts::of),
        }
    }

    fn running(&self, ws: &str) -> Running {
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
            subagents: match group.subagents.len() {
                0 => None,
                1 => Some("1 subagent".to_owned()),
                many => Some(format!("{many} subagents")),
            },
            usage: Some(usage(group)),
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

fn usage(group: &PerfProcGroup) -> String {
    let cpu = cpu_text(group.cpu_pct.get());
    let memory = memory_text(group.rss_kb.get());

    format!("cpu {cpu} \u{b7} {memory} \u{b7} {} procs", group.procs)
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
    pub(crate) fn element(self, theme: &Theme, picker: Option<AnyElement>) -> AnyElement {
        let muted = rgb(theme.color(Token::InkMuted).hex());
        let fact = |words: String| {
            div()
                .min_w_0()
                .truncate()
                .typeset(text::LABEL)
                .text_color(muted)
                .child(words)
        };
        let context = self.context.map(|context| context_fact(theme, context));
        let count = |words: String| fact(words).flex_none();

        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .child(
                div()
                    .flex_none()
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
            .children(self.running.subagents.map(fact))
            .children(self.running.usage.map(fact))
            .children(context)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn procs(at: &str, cpu: &str, kb: u64, subagents: &str) -> String {
        format!(
            r#"{{{at}"groups":[{{"name":"w1","kind":"workspace","urgent":false,"procs":3,"cpuPct":{cpu},"rssKb":{kb},"roots":[],"subagents":[{subagents}]}}]}}"#
        )
    }

    fn claim(branch: Option<&str>) -> Claim {
        Claim {
            repo: "app".to_owned(),
            branch: branch.map(str::to_owned),
            pr: None,
            ci: None,
            failing: Vec::new(),
        }
    }

    #[test]
    fn the_heading_says_what_the_workspace_runs() {
        let one = r#"{"id":"a","kind":"x"}"#;
        let two = r#"{"id":"a","kind":"x"},{"id":"b","kind":"x"}"#;
        let cases = [
            (
                procs(r#""at":1,"#, "15.4", 3_250_586, two),
                "w1",
                Some("2 subagents"),
                Some("cpu 15% \u{b7} 3.1G \u{b7} 3 procs"),
            ),
            (
                procs(r#""at":1,"#, "2.25", 2048, one),
                "w1",
                Some("1 subagent"),
                Some("cpu 2.2% \u{b7} 2M \u{b7} 3 procs"),
            ),
            (
                procs(r#""at":1,"#, "0", 512, ""),
                "w1",
                None,
                Some("cpu 0.0% \u{b7} 512K \u{b7} 3 procs"),
            ),
            (procs("", "15", 512, one), "w1", None, None),
            (procs(r#""at":1,"#, "15", 512, one), "w2", None, None),
        ];
        for (body, ws, subagents, usage) in cases {
            let mut heading = AgentHeading::default();
            heading.apply(&body, Some(ws));

            assert_eq!(
                heading.of(ws, &[], None).running,
                Running {
                    subagents: subagents.map(str::to_owned),
                    usage: usage.map(str::to_owned),
                }
            );
        }
    }

    #[test]
    fn a_sample_redraws_only_when_the_shown_words_change() {
        let mut heading = AgentHeading::default();
        let sample = |at: &str, cpu: &str| procs(at, cpu, 512, "");

        let changes = [
            heading.apply(&sample(r#""at":1,"#, "15"), Some("w1")),
            heading.apply(&sample(r#""at":2,"#, "15.2"), Some("w1")),
            heading.apply(&sample(r#""at":3,"#, "41"), Some("w1")),
            heading.apply(&sample(r#""at":4,"#, "90"), Some("w2")),
            heading.apply("not json", Some("w1")),
        ];

        assert_eq!(changes, [true, false, true, false, false]);
        assert_eq!(
            [heading.forget(Some("w1")), heading.forget(Some("w1"))],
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
            let heading = AgentHeading::default().of("w1", &[], Some(&face));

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
            let heading = AgentHeading::default().of("w1", &claims, Some(&face));

            assert_eq!(
                (heading.branch.as_deref(), heading.context),
                (want, Some(context))
            );
        }
    }
}
