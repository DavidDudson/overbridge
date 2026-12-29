use std::collections::HashSet;

use ob_diff::FileDiff;
use ob_diffview::ThreadSpot;
use ob_proto::gui::PrThread;

const WIDTH: usize = 96;
const BODY_LINES: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thread {
    pub repo: String,
    pub thread: PrThread,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Threads {
    items: Vec<Thread>,
    repos: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Placed {
    pub files: Vec<Vec<ThreadSpot>>,
    pub loose: Vec<ThreadSpot>,
}

fn clean(text: &str) -> String {
    text.replace(char::is_control, " ")
}

fn wrap(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines().map(clean) {
        let mut rest = paragraph.trim_end();
        while let Some((cut, _)) = rest.char_indices().nth(WIDTH) {
            let head = rest.get(..cut).unwrap_or_default();
            let at = head.rfind(' ').filter(|at| *at > 0).unwrap_or(cut);
            lines.push(rest.get(..at).unwrap_or_default().to_owned());
            rest = rest.get(at..).unwrap_or_default().trim_start();
        }
        if !rest.is_empty() {
            lines.push(rest.to_owned());
        }
    }
    lines
}

/// Whether the thread is only comments of the user's unsubmitted review.
#[must_use]
pub fn pending_only(thread: &PrThread) -> bool {
    !thread.comments.is_empty() && thread.comments.iter().all(|comment| comment.pending)
}

pub(crate) fn toggle_key(thread: &PrThread) -> String {
    format!("{} {}", thread.id, thread.resolved)
}

impl Threads {
    #[must_use]
    pub const fn new(items: Vec<Thread>, repos: Vec<String>) -> Self {
        Self { items, repos }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(crate) fn item(&self, index: usize) -> Option<&Thread> {
        self.items.get(index)
    }

    /// The comments of the unsubmitted review on the PR `repo`.
    #[must_use]
    pub fn pending(&self, repo: &str) -> usize {
        self.items
            .iter()
            .filter(|item| item.repo == repo)
            .flat_map(|item| &item.thread.comments)
            .filter(|comment| comment.pending)
            .count()
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<&PrThread> {
        self.items.get(index).map(|item| &item.thread)
    }

    #[must_use]
    pub fn lines(&self, index: usize, open: bool) -> Vec<String> {
        let Some(thread) = self.get(index) else {
            return Vec::new();
        };
        let mut facts = vec![if pending_only(thread) {
            "pending".to_owned()
        } else if thread.resolved {
            "resolved".to_owned()
        } else {
            "unresolved".to_owned()
        }];
        if thread.outdated {
            facts.push("outdated".to_owned());
        }
        facts.extend(thread.line.map(|line| {
            thread.start_line.map_or_else(
                || format!("L{line}"),
                |start| format!("L{start}\u{2013}{line}"),
            )
        }));
        let item = self.items.get(index);
        if let Some(item) = item.filter(|item| self.repos.iter().any(|repo| *repo != item.repo)) {
            facts.push(clean(&item.repo));
        }
        facts.push(clean(&thread.path));
        let mark = if open { "\u{25be}" } else { "\u{25b8}" };
        let mut head = format!("{mark} {}", facts.join(" \u{b7} "));
        if !open {
            let first = thread.comments.first();
            let said = first.map(|comment| {
                let body = wrap(&comment.body).into_iter().next().unwrap_or_default();
                format!(" \u{b7} {}: {body}", clean(&comment.author))
            });
            head.push_str(&said.unwrap_or_default());
            return vec![head];
        }
        let mut lines = vec![head];
        for comment in &thread.comments {
            let day: String = comment.at.chars().take(10).collect();
            let bot = if comment.bot { " [bot]" } else { "" };
            let unsent = if comment.pending && !pending_only(thread) {
                " \u{b7} pending"
            } else {
                ""
            };
            lines.push(format!(
                "{}{bot}  {}{unsent}",
                clean(&comment.author),
                clean(&day)
            ));
            let body = wrap(&comment.body);
            let more = body.len().saturating_sub(BODY_LINES);
            lines.extend(
                body.into_iter()
                    .take(BODY_LINES)
                    .map(|line| format!("  {line}")),
            );
            if more > 0 {
                lines.push(format!("  \u{2026} {more} more lines"));
            }
        }
        lines
    }

    pub(crate) fn is_open(&self, index: usize, toggled: &HashSet<String>) -> bool {
        self.get(index)
            .is_some_and(|thread| thread.resolved == toggled.contains(&toggle_key(thread)))
    }

    pub(crate) fn placed(&self, files: &[FileDiff], toggled: &HashSet<String>) -> Placed {
        let mut placed = Placed {
            files: vec![Vec::new(); files.len()],
            loose: Vec::new(),
        };
        for (index, item) in self.items.iter().enumerate() {
            let thread = &item.thread;
            let spot = ThreadSpot {
                thread: index,
                rows: self.lines(index, self.is_open(index, toggled)).len(),
                line: thread.line.and_then(|line| usize::try_from(line).ok()),
                old: thread.old,
            };
            let file = files.iter().enumerate().position(|(at, diff)| {
                diff.path == thread.path && self.repos.get(at).is_none_or(|repo| *repo == item.repo)
            });
            match file.and_then(|at| placed.files.get_mut(at)) {
                Some(spots) => spots.push(spot),
                None => placed.loose.push(spot),
            }
        }
        placed
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn thread(repo: &str) -> Thread {
        let thread = PrThread {
            id: repo.to_owned(),
            path: "a.rs".to_owned(),
            line: Some(3),
            start_line: None,
            old: false,
            resolved: false,
            outdated: false,
            comments: Vec::new(),
        };
        Thread {
            repo: repo.to_owned(),
            thread,
        }
    }

    #[test]
    fn a_thread_folded_by_hand_stays_folded_once_resolved() {
        let mut found = thread("acme/api#2");
        let toggled = HashSet::from([toggle_key(&found.thread)]);
        found.thread.resolved = true;
        let threads = Threads::new(vec![found], Vec::new());

        assert!(!threads.is_open(0, &toggled));
    }

    #[test]
    fn a_head_names_its_pr_only_when_the_review_has_more_than_one() {
        let head = |repos: &[&str]| {
            let repos = repos.iter().map(|repo| (*repo).to_owned()).collect();
            Threads::new(vec![thread("acme/api#2")], repos).lines(0, false)
        };
        assert_eq!(
            head(&["acme/api#2"]),
            ["\u{25b8} unresolved \u{b7} L3 \u{b7} a.rs"]
        );
        assert_eq!(
            head(&["acme/web#1", "acme/api#2"]),
            ["\u{25b8} unresolved \u{b7} L3 \u{b7} acme/api#2 \u{b7} a.rs"]
        );
    }
}
