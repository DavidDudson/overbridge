//! What the fleet components show, worked out without a window.

use gpui::SharedString;

use crate::agent_status::AgentState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Thread {
    /// Unique among the threads of a tree.
    pub(crate) id: SharedString,
    pub(crate) title: SharedString,
    pub(crate) state: AgentState,
    /// The seconds since its last activity, none when it has had none.
    pub(crate) idle_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Project {
    /// Unique among the projects of a tree.
    pub(crate) id: SharedString,
    pub(crate) name: SharedString,
    pub(crate) threads: Vec<Thread>,
}

impl Project {
    pub(crate) fn needs_you(&self) -> usize {
        self.threads
            .iter()
            .filter(|thread| thread.state == AgentState::NeedsYou)
            .count()
    }
}

const fn rank(state: AgentState) -> u8 {
    match state {
        AgentState::NeedsYou => 0,
        AgentState::Running => 1,
        AgentState::Failed => 2,
        AgentState::Done => 3,
        AgentState::Queued => 4,
        AgentState::Idle => 5,
    }
}

/// Orders each project's threads by status, then by the latest activity. Projects stay as given.
pub(crate) fn sorted(mut projects: Vec<Project>) -> Vec<Project> {
    for project in &mut projects {
        project
            .threads
            .sort_by_key(|thread| (rank(thread.state), thread.idle_secs.unwrap_or(u64::MAX)));
    }
    projects
}

/// `latest` in the order of `shown`, so that no row moves under the pointer. What `shown` lacks goes last.
pub(crate) fn held(shown: &[Project], mut latest: Vec<Project>) -> Vec<Project> {
    latest.sort_by_key(|project| {
        let at = shown.iter().position(|old| old.id == project.id);
        at.unwrap_or(usize::MAX)
    });
    for project in &mut latest {
        let Some(old) = shown.iter().find(|old| old.id == project.id) else {
            continue;
        };
        project.threads.sort_by_key(|thread| {
            let at = old.threads.iter().position(|row| row.id == thread.id);
            at.unwrap_or(usize::MAX)
        });
    }
    latest
}

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// How long ago something last changed, in its largest whole unit.
pub(crate) fn age(secs: u64) -> String {
    match secs {
        0..MINUTE => "now".to_owned(),
        MINUTE..HOUR => format!("{}m", secs / MINUTE),
        HOUR..DAY => format!("{}h", secs / HOUR),
        _ => format!("{}d", secs / DAY),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn thread(id: &'static str, state: AgentState, idle_secs: Option<u64>) -> Thread {
        Thread {
            id: id.into(),
            title: id.into(),
            state,
            idle_secs,
        }
    }

    fn project(id: &'static str, threads: Vec<Thread>) -> Project {
        Project {
            id: id.into(),
            name: id.into(),
            threads,
        }
    }

    fn order(projects: &[Project]) -> Vec<(&str, Vec<&str>)> {
        projects
            .iter()
            .map(|project| {
                let threads = project.threads.iter().map(|thread| thread.id.as_ref());
                (project.id.as_ref(), threads.collect())
            })
            .collect()
    }

    #[test]
    fn threads_sort_by_status_then_latest_activity() {
        use AgentState::{Done, Failed, Idle, NeedsYou, Queued, Running};

        let projects = vec![
            project(
                "b",
                vec![
                    thread("idle", Idle, Some(1)),
                    thread("queued", Queued, None),
                    thread("done", Done, Some(1)),
                    thread("failed", Failed, Some(1)),
                    thread("quiet", Running, None),
                    thread("old", Running, Some(90)),
                    thread("new", Running, Some(2)),
                    thread("asks", NeedsYou, Some(500)),
                ],
            ),
            project("a", vec![]),
        ];

        assert_eq!(
            order(&sorted(projects)),
            [
                (
                    "b",
                    vec![
                        "asks", "new", "old", "quiet", "failed", "done", "queued", "idle"
                    ]
                ),
                ("a", vec![]),
            ]
        );
    }

    #[test]
    fn a_held_order_keeps_rows_in_place_with_the_latest_data() {
        use AgentState::{NeedsYou, Running};

        let shown = [
            project(
                "p",
                vec![
                    thread("one", Running, Some(1)),
                    thread("gone", Running, Some(2)),
                    thread("two", Running, Some(3)),
                ],
            ),
            project("q", vec![]),
        ];
        let latest = vec![
            project("new", vec![]),
            project("q", vec![]),
            project(
                "p",
                vec![
                    thread("added", NeedsYou, Some(0)),
                    thread("two", NeedsYou, Some(0)),
                    thread("one", Running, Some(9)),
                ],
            ),
        ];

        let held = held(&shown, latest);

        assert_eq!(
            order(&held),
            [
                ("p", vec!["one", "two", "added"]),
                ("q", vec![]),
                ("new", vec![]),
            ]
        );
        assert_eq!(held[0].threads[1].state, NeedsYou);
        assert_eq!(held[0].needs_you(), 2);
    }

    #[test]
    fn an_age_reads_in_its_largest_whole_unit() {
        let cases = [
            (0, "now"),
            (59, "now"),
            (60, "1m"),
            (3_599, "59m"),
            (3_600, "1h"),
            (86_399, "23h"),
            (86_400, "1d"),
            (900_000, "10d"),
        ];

        for (secs, shown) in cases {
            assert_eq!(age(secs), shown, "{secs}s");
        }
    }
}
