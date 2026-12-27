use std::rc::Rc;

use gpui::{
    AnyElement, FontWeight, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb,
};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Claim, ContextUse, Face, TaskTally, Theme, Token};
use ob_gui_views::{UsageChip, UsageDetail, usage_chips, usage_detail};
use ob_proto::gui::perf::{ProcKind, Procs};
use ob_proto::gui::{Agent, AgentSettings};

use crate::agent_usage_view::{OnUsage, UsageChips, UsageInput};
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
    /// The workspace whose popover a press holds open.
    pinned: Option<String>,
    /// The chips are the shown workspace's, so a resting pointer follows a switch.
    over_chips: bool,
    over_panel: Option<String>,
    /// A press closed it: hovering opens it again only after the pointer leaves the chips.
    dismissed: bool,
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
        self.over_chips = false;
        self.over_panel = None;

        before != shown.map(|ws| self.running(ws))
    }

    /// Whether the header changed.
    pub(crate) fn usage_input(&mut self, ws: &str, input: UsageInput) -> bool {
        let before = self.running(ws);
        let here = |over: bool| over.then(|| ws.to_owned());
        match input {
            UsageInput::OverChips(over) => {
                self.over_chips = over;
                self.dismissed &= over;
            }
            UsageInput::OverPanel(over) => self.over_panel = here(over),
            UsageInput::Press => {
                self.dismissed = self.pinned.as_deref() == Some(ws);
                self.pinned = here(!self.dismissed);
                if self.dismissed {
                    self.over_panel = None;
                }
            }
            UsageInput::Away => {
                self.pinned = None;
                self.over_chips = false;
                self.over_panel = None;
                self.dismissed = false;
            }
        }

        before != self.running(ws)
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

        let is_here = |held: &Option<String>| held.as_deref() == Some(ws);
        let open = is_here(&self.pinned)
            || is_here(&self.over_panel)
            || (self.over_chips && !self.dismissed);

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
            heading.apply(&body, Some(ws));

            assert_eq!(texts(&heading.of(ws, &[], None).running), want);
        }
    }

    #[test]
    fn a_sample_redraws_only_when_what_is_shown_changes() {
        let mut heading = AgentHeading::default();
        let sample = |at: &str, cpu: &str| procs(at, cpu, 512);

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
    fn hover_opens_the_popover_and_a_press_holds_it() {
        use UsageInput::{Away, OverChips, OverPanel, Press};

        let mut heading = AgentHeading::default();
        heading.apply(&procs(r#""at":1,"#, "15", 512), Some("w1"));
        let steps = [
            (OverChips(true), true),
            (OverPanel(true), true),
            (OverChips(false), true),
            (OverPanel(false), false),
            (OverChips(true), true),
            (Press, true),
            (OverChips(false), true),
            (Away, false),
            (OverChips(true), true),
            (Press, true),
            (Press, false),
            (Press, true),
            (Press, false),
            (OverChips(false), false),
            (OverChips(true), true),
            (Away, false),
        ];
        for (at, (input, open)) in steps.into_iter().enumerate() {
            heading.usage_input("w1", input);

            let shown = heading.of("w1", &[], None).running.detail.is_some();
            assert_eq!(shown, open, "step {at}: {input:?}");
        }
    }

    #[test]
    fn a_pointer_resting_on_the_chips_opens_the_next_workspace_s_popover() {
        let mut heading = AgentHeading::default();
        heading.apply(&procs(r#""at":1,"#, "15", 512), Some("w1"));
        heading.usage_input("w1", UsageInput::OverChips(true));

        let next = procs(r#""at":2,"#, "15", 512).replace("w1", "w2");
        heading.apply(&next, Some("w2"));

        assert!(heading.of("w2", &[], None).running.detail.is_some());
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
