use std::collections::{HashSet, VecDeque};

use serde_json::{Value, json};

use crate::worklist_board::Ctx;
use crate::worklist_pr::repository_of;

const BATCH: usize = 25;

pub const MAX_OUTSIDE: usize = 200;

const PAGE: usize = 50;

pub(crate) const BLOCKING: &str =
    "blocking(first:50){pageInfo{hasNextPage}nodes{number url state repository{nameWithOwner}}}";

/// A walk over the items blocked outside a work list, and the edges it finds.
#[derive(Debug)]
pub struct Walk<T = (String, u64)> {
    seen: HashSet<String>,
    queue: VecDeque<T>,
    edges: Vec<(String, String)>,
    reread: Vec<String>,
    truncated: bool,
    capped: bool,
}

impl<T> Default for Walk<T> {
    fn default() -> Self {
        Self {
            seen: HashSet::new(),
            queue: VecDeque::new(),
            edges: Vec::new(),
            reread: Vec::new(),
            truncated: false,
            capped: false,
        }
    }
}

impl<T> Walk<T> {
    #[must_use]
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Takes the next `size` queued items, or all that are left.
    pub fn take_queued(&mut self, size: usize) -> Vec<T> {
        self.queue.drain(..size.min(self.queue.len())).collect()
    }

    /// Records that counting stopped at [`MAX_OUTSIDE`].
    pub const fn cap(&mut self) {
        self.capped = true;
    }

    pub fn see(&mut self, listed: impl IntoIterator<Item = String>) {
        self.seen.extend(listed);
    }

    pub fn reading(&mut self, blocker: &str) {
        self.reread.push(blocker.to_owned());
    }

    pub fn edge(&mut self, from: &str, to: &str, next: T) {
        self.edges.push((from.to_owned(), to.to_owned()));

        if self.seen.insert(to.to_owned()) {
            self.queue.push_back(next);
        }
    }

    pub fn finished(&mut self, key: &str) {
        self.edges.retain(|(_, to)| to != key);
    }

    #[must_use]
    pub fn limits(&self) -> Vec<String> {
        let capped = self.capped.then(|| {
            format!("more than {MAX_OUTSIDE} tickets wait outside the list, counting stopped there")
        });
        let truncated = self.truncated.then(|| {
            format!("a ticket blocks more than {PAGE} others, only the first {PAGE} are counted")
        });

        capped.into_iter().chain(truncated).collect()
    }

    #[must_use]
    pub fn reread(&self) -> Vec<String> {
        self.reread.clone()
    }

    #[must_use]
    pub fn waits(self, repo: &str) -> Vec<Value> {
        self.edges
            .into_iter()
            .map(|(blocker, blocked)| json!({ "repo": repo, "blocker": blocker, "blocked": blocked }))
            .collect()
    }
}

impl Walk {
    #[must_use]
    pub fn new(rows: &[Value]) -> Self {
        let mut walk = Self::default();

        walk.see(
            rows.iter()
                .filter_map(|row| row.get("url")?.as_str().map(str::to_owned)),
        );

        walk
    }

    pub(crate) fn take(&mut self, blocker: &str, issue: &Value) {
        if blocker.is_empty() {
            return;
        }
        self.reading(blocker);
        self.truncated |= issue
            .pointer("/blocking/pageInfo/hasNextPage")
            .and_then(Value::as_bool)
            == Some(true);
        let open = issue
            .pointer("/blocking/nodes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|node| node.get("state").and_then(Value::as_str) == Some("OPEN"));

        for node in open {
            let (Some(url), Some(number), Some(slug)) = (
                node.get("url").and_then(Value::as_str),
                node.get("number").and_then(Value::as_u64),
                node.pointer("/repository/nameWithOwner")
                    .and_then(Value::as_str),
            ) else {
                continue;
            };

            self.edge(blocker, url, (slug.to_owned(), number));
        }
    }

    /// # Errors
    /// Why a query of the blocked items could not be read.
    pub fn follow(&mut self, ctx: &Ctx<'_>) -> Result<(), String> {
        let mut followed = 0;

        while let Some((slug, _)) = self.queue.front().cloned() {
            if followed >= MAX_OUTSIDE {
                self.capped = true;
                break;
            }
            let (mut batch, rest): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut self.queue)
                .into_iter()
                .partition(|(repo, _)| *repo == slug);
            let later = batch.split_off(BATCH.min(batch.len()));

            self.queue = later.into_iter().chain(rest).collect();
            followed = followed.saturating_add(batch.len());
            let asked: String = batch
                .iter()
                .map(|(_, number)| format!("i{number}:issue(number:{number}){{url {BLOCKING}}} "))
                .collect::<Vec<_>>()
                .concat();
            let repository = repository_of(
                ctx,
                &slug,
                "blocked tickets",
                &format!(
                    "query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{asked}}}}}"
                ),
            )?;

            self.take_all(&repository);
        }

        Ok(())
    }

    fn take_all(&mut self, repository: &Value) {
        let issues = repository
            .as_object()
            .into_iter()
            .flat_map(serde_json::Map::values);

        for issue in issues {
            let url = issue.get("url").and_then(Value::as_str).unwrap_or("");

            self.take(url, issue);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_off_blocking_list_is_noted() {
        let mut walk = Walk::new(&[]);

        walk.take(
            "u1",
            &json!({"blocking":{"pageInfo":{"hasNextPage":true},"nodes":[]}}),
        );

        assert_eq!(
            walk.limits(),
            ["a ticket blocks more than 50 others, only the first 50 are counted"]
        );
    }
}
