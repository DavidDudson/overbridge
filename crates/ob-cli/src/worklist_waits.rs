use std::collections::{HashSet, VecDeque};

use serde_json::{Value, json};

use crate::worklist_board::Ctx;
use crate::worklist_pr::repository_of;

const BATCH: usize = 25;

const MAX_OUTSIDE: usize = 200;

pub(crate) const BLOCKING: &str =
    "blocking(first:50){nodes{number url state repository{nameWithOwner}}}";

pub(crate) struct Walk {
    seen: HashSet<String>,
    queue: VecDeque<(String, u64)>,
    edges: Vec<(String, String)>,
}

impl Walk {
    pub(crate) fn new(rows: &[Value]) -> Self {
        Self {
            seen: rows
                .iter()
                .filter_map(|row| row.get("url")?.as_str().map(str::to_owned))
                .collect(),
            queue: VecDeque::new(),
            edges: Vec::new(),
        }
    }

    pub(crate) fn take(&mut self, blocker: &str, issue: &Value) {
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

            if blocker.is_empty() {
                continue;
            }
            self.edges.push((blocker.to_owned(), url.to_owned()));

            if self.seen.insert(url.to_owned()) {
                self.queue.push_back((slug.to_owned(), number));
            }
        }
    }

    pub(crate) fn follow(&mut self, ctx: &Ctx<'_>) -> Result<(), String> {
        let mut followed = 0;

        while let Some((slug, _)) = self.queue.front().cloned() {
            if followed >= MAX_OUTSIDE {
                return Err(format!(
                    "more than {MAX_OUTSIDE} tickets wait outside the list, counting stopped there"
                ));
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

    pub(crate) fn waits(self, repo: &str) -> Vec<Value> {
        self.edges
            .into_iter()
            .map(|(blocker, blocked)| json!({ "repo": repo, "blocker": blocker, "blocked": blocked }))
            .collect()
    }
}
