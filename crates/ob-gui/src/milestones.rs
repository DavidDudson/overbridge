//! What the title bar's milestone log says and where a press on an entry goes.

use std::collections::{HashSet, VecDeque};

use gpui::{FocusHandle, Task};
use ob_proto::gui::{Milestone, MilestoneKind, Milestones};

use crate::hold;
use crate::lucide::Lucide;
use crate::needed::Spot;

#[derive(Debug, Default)]
pub(crate) struct Menu {
    pub(crate) open: bool,
    /// The press that closes the panel from outside must leave the button's own press to it.
    pub(crate) over_button: bool,
    pub(crate) entries: Vec<Milestone>,
    pub(crate) news: News,
    /// The one wait that moves the announcement on; replacing it drops the one before.
    pub(crate) wait: Option<Task<()>>,
    /// Held here: an animation's wrapper would give the button a new one at each step.
    pub(crate) focus: Option<FocusHandle>,
    /// The first read is history, not news.
    read: bool,
}

impl Menu {
    /// A body that cannot be read keeps the log held. Returns whether to redraw an open log.
    pub(crate) fn apply(&mut self, body: Option<String>) -> bool {
        let Some(view) = body.and_then(|text| serde_json::from_str::<Milestones>(&text).ok())
        else {
            return false;
        };
        let changed = self.entries != view.entries;
        if self.read {
            self.news.announce(fresh(&self.entries, &view.entries));
        }
        self.read = true;
        self.entries = view.entries;

        changed && self.open
    }
}

/// The most milestones waiting to be announced; older ones are left to the log.
const ANNOUNCED: usize = 5;

/// What makes an entry the same one on the next read.
fn identity(entry: &Milestone) -> (u64, &str, &str, u64) {
    (entry.at_ms, entry.kind.as_str(), &entry.repo, entry.number)
}

/// The newest entries of `now` that `before` did not hold, oldest first.
fn fresh(before: &[Milestone], now: &[Milestone]) -> Vec<Milestone> {
    let held: HashSet<_> = before.iter().map(identity).collect();
    let mut new: Vec<Milestone> = now
        .iter()
        .filter(|entry| !held.contains(&identity(entry)))
        .take(ANNOUNCED)
        .cloned()
        .collect();
    new.reverse();

    new
}

/// Where the announcement of one milestone is.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    #[default]
    What,
    Which,
    /// The control is narrowing again.
    Closing,
}

/// The milestones the title bar has yet to announce; the first is on show.
#[derive(Debug, Default)]
pub(crate) struct News {
    queue: VecDeque<Milestone>,
    step: Step,
    /// Counts the times the control opened, so each opening animates once.
    episode: u64,
}

impl News {
    pub(crate) fn announce(&mut self, new: Vec<Milestone>) {
        if new.is_empty() {
            return;
        }
        if self.step == Step::Closing {
            self.queue.clear();
        }
        if self.queue.is_empty() {
            self.step = Step::What;
            self.episode = self.episode.wrapping_add(1);
        }
        self.queue.extend(new);
        // the one on show stays; the oldest of those waiting go first
        while self.queue.len() > ANNOUNCED {
            let _dropped = self.queue.remove(1);
        }
    }

    /// The step on show and the opening it belongs to; none at rest.
    pub(crate) fn shown(&self) -> Option<(Step, u64)> {
        (!self.queue.is_empty()).then_some((self.step, self.episode))
    }

    pub(crate) fn text(&self) -> Option<String> {
        let entry = self.queue.front()?;

        Some(match self.step {
            Step::What => said(entry.kind, entry.by.as_deref()).1,
            Step::Which | Step::Closing => format!("{}#{}", short(&entry.repo), entry.number),
        })
    }

    /// On to the next step. With `still` set the control closes at once.
    pub(crate) fn advance(&mut self, still: bool) {
        match self.step {
            Step::What => self.step = Step::Which,
            Step::Which if self.queue.len() > 1 => self.next(),
            Step::Which if !still => self.step = Step::Closing,
            Step::Which | Step::Closing => self.queue.clear(),
        }
    }

    /// The milestone on show, which is announced no further.
    pub(crate) fn take(&mut self) -> Option<Milestone> {
        let entry = self.queue.front().cloned()?;
        if self.step == Step::Closing {
            self.queue.clear();
        } else {
            self.next();
        }

        Some(entry)
    }

    fn next(&mut self) {
        let _done = self.queue.pop_front();
        self.step = Step::What;
    }
}

fn short(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

/// One drawn entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) icon: Lucide,
    pub(crate) what: String,
    /// Such as `app#7 · feat: add it`.
    pub(crate) detail: String,
    pub(crate) when: String,
    pub(crate) target: Spot,
}

fn said(kind: MilestoneKind, by: Option<&str>) -> (Lucide, String) {
    match (kind, by) {
        (MilestoneKind::Opened, _) => (Lucide::GitPullRequest, "PR opened".to_owned()),
        (MilestoneKind::Merged, _) => (Lucide::GitMerge, "PR merged".to_owned()),
        (MilestoneKind::Approved, Some(by)) => (Lucide::Check, format!("{by} approved")),
        (MilestoneKind::Approved, None) => (Lucide::Check, "PR approved".to_owned()),
        (MilestoneKind::ReviewRequested, Some(by)) => {
            (Lucide::Users, format!("{by} asks for review"))
        }
        (MilestoneKind::ReviewRequested, None) => (Lucide::Users, "Review requested".to_owned()),
        (MilestoneKind::Pushed, _) => (Lucide::ArrowUp, "PR pushed".to_owned()),
        (MilestoneKind::Unknown, _) => (Lucide::Milestone, "Milestone".to_owned()),
    }
}

/// The entry as drawn at `now_ms`: a press opens its workspace while that is one of `listed`, else its PR.
pub(crate) fn line(entry: &Milestone, now_ms: u64, listed: &[&str]) -> Line {
    let (icon, what) = said(entry.kind, entry.by.as_deref());
    let repo = short(&entry.repo);
    let target = entry
        .ws
        .as_deref()
        .filter(|ws| listed.contains(ws))
        .map_or_else(
            || Spot::Url(entry.url.clone()),
            |ws| Spot::Workspace(ws.to_owned()),
        );

    Line {
        icon,
        what,
        detail: format!("{repo}#{} · {}", entry.number, entry.title),
        when: hold::since(entry.at_ms, now_ms),
        target,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approved(ws: Option<&str>) -> Milestone {
        Milestone {
            at_ms: 1_000,
            kind: MilestoneKind::Approved,
            repo: "o/app".to_owned(),
            number: 7,
            title: "feat: add it".to_owned(),
            url: "https://github.com/o/app/pull/7".to_owned(),
            ws: ws.map(str::to_owned),
            by: Some("bo".to_owned()),
        }
    }

    #[test]
    fn an_entry_says_who_what_and_when() {
        let drawn = line(&approved(Some("w1")), 7_201_000, &["w1"]);

        assert_eq!(
            (
                drawn.what.as_str(),
                drawn.detail.as_str(),
                drawn.when.as_str()
            ),
            ("bo approved", "app#7 · feat: add it", "2h ago")
        );
    }

    fn numbered(number: u64) -> Milestone {
        Milestone {
            number,
            ..approved(None)
        }
    }

    fn read(entries: &[Milestone]) -> Option<String> {
        serde_json::to_string(&Milestones {
            entries: entries.to_vec(),
        })
        .ok()
    }

    /// Every text the control shows from here until it rests.
    fn played(news: &mut News) -> Vec<String> {
        std::iter::from_fn(|| {
            let text = news.text()?;
            news.advance(true);
            Some(text)
        })
        .collect()
    }

    #[test]
    fn only_entries_new_since_the_last_read_are_announced_oldest_first() {
        let mut menu = Menu::default();

        menu.apply(read(&[numbered(1)]));
        let first = menu.news.text();
        menu.apply(read(&[numbered(3), numbered(2), numbered(1)]));

        assert_eq!(first, None);
        assert_eq!(
            played(&mut menu.news),
            ["bo approved", "app#2", "bo approved", "app#3"]
        );
    }

    #[test]
    fn a_backlog_announces_the_five_newest() {
        let mut menu = Menu::default();
        let newest_first: Vec<Milestone> = (1..=7).rev().map(numbered).collect();

        menu.apply(read(&[]));
        menu.apply(read(&newest_first));

        let which: Vec<String> = played(&mut menu.news)
            .into_iter()
            .skip(1)
            .step_by(2)
            .collect();
        assert_eq!(which, ["app#3", "app#4", "app#5", "app#6", "app#7"]);
    }

    #[test]
    fn the_control_narrows_after_the_last_unless_motion_is_reduced() {
        for (still, expected) in [(false, Some(Step::Closing)), (true, None)] {
            let mut news = News::default();
            news.announce(vec![numbered(1)]);

            news.advance(still);
            news.advance(still);

            assert_eq!(news.shown().map(|(step, _)| step), expected, "{still}");
        }
    }

    #[test]
    fn a_press_takes_the_one_on_show_and_moves_on() {
        let mut news = News::default();
        news.announce(vec![numbered(1), numbered(2)]);

        let taken = news.take().map(|entry| entry.number);

        assert_eq!(
            (taken, news.text()),
            (Some(1), Some("bo approved".to_owned()))
        );
        assert_eq!(news.take().map(|entry| entry.number), Some(2));
        assert_eq!(news.shown(), None);
    }

    #[test]
    fn a_press_opens_the_workspace_or_the_pr() {
        let pr = || Spot::Url("https://github.com/o/app/pull/7".to_owned());

        for (ws, expected) in [
            (Some("w1"), Spot::Workspace("w1".to_owned())),
            (Some("gone"), pr()),
            (None, pr()),
        ] {
            assert_eq!(
                line(&approved(ws), 1_000, &["w1"]).target,
                expected,
                "{ws:?}"
            );
        }
    }
}
