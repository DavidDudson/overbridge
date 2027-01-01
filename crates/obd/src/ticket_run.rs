//! `GET /view/ticket?id=<id>&repo=<repo>`: one ticket, issue or project, as the reader draws it.
//! Issues come from the item store, the rest from each tracker's reader. Every string it holds is tracker text.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use ob_cache::{Cache, GetOptions, Options};
use ob_forge::ForgeItem;
use ob_proto::gui::{TicketComment, TicketDoc, TicketField, TicketLink};
use ob_tickets::{ReadProvider, Said};
use serde_json::json;

use crate::gh_run::{GhHandle, Readable, query_value};
use crate::handler::Reply;
use crate::watch_stacks::repo_slugs;

pub(crate) const PATH: &str = "/view/ticket";

const READ_LIMIT: Duration = Duration::from_secs(60);
const FRESH_MS: i64 = 60_000;

#[derive(Debug, PartialEq, Eq)]
enum Ask {
    /// An id a tracker's reader claims.
    Named(String),
    Issue {
        repo: String,
        number: u64,
    },
}

fn reader(id: &str) -> Option<ReadProvider> {
    crate::providers::WORK
        .iter()
        .map(|provider| provider.reader)
        .find(|reader| reader.claims(id))
}

/// What the words name. Only these shapes reach a tracker, so no word can pass as a flag or a path.
fn asked(id: &str, repo: Option<&str>, slug_of: impl Fn(&str) -> Option<String>) -> Option<Ask> {
    let plain = |word: &str| {
        !word.is_empty()
            && !word.starts_with(['-', '.'])
            && word
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || "-_.".contains(ch))
    };
    let bare = id.strip_prefix('#').unwrap_or(id);

    match bare.parse::<u64>() {
        Ok(number) => {
            let repo = repo?;
            let slug = match repo.split_once('/') {
                Some(_) => repo.to_owned(),
                None => slug_of(repo)?,
            };
            // a repo name, unlike an owner, may start with a dot
            slug.split_once('/').filter(|(owner, name)| {
                let rest = name.strip_prefix('.').unwrap_or(name);
                plain(owner) && (plain(name) || plain(rest))
            })?;
            Some(Ask::Issue { repo: slug, number })
        }
        Err(_) => reader(id).map(|_| Ask::Named(id.to_owned())),
    }
}

fn issue_doc(item: &ForgeItem) -> TicketDoc {
    let linked = |other: &ob_forge::ItemRef| TicketLink {
        id: other.number.to_string(),
        repo: other.repo.clone(),
        title: other.title.clone(),
        status: other.state.clone(),
    };
    let blockers = item
        .blocked_by
        .iter()
        .flatten()
        .map(|other| format!("{}#{} ({})", other.repo, other.number, other.state))
        .collect::<Vec<_>>();
    let fields = [
        ("author", item.author.clone().unwrap_or_default()),
        ("labels", item.labels.join(", ")),
        ("milestone", item.milestone.clone().unwrap_or_default()),
        ("blocked by", blockers.join(", ")),
        ("updated", item.updated_at.clone().unwrap_or_default()),
    ];
    let comments: Vec<TicketComment> = item
        .comments
        .iter()
        .flatten()
        .map(|comment| TicketComment {
            author: comment.author.clone().unwrap_or_else(|| "ghost".to_owned()),
            at: comment.at.clone().unwrap_or_default(),
            body: comment.body.clone(),
        })
        .collect();

    TicketDoc {
        id: item.number.to_string(),
        repo: item.repo.clone(),
        kind: match item.kind {
            ob_forge::ItemKind::Issue => "Issue",
            ob_forge::ItemKind::Pr => "Pull request",
        }
        .to_owned(),
        title: item.title.clone(),
        url: item.url.clone(),
        status: item.state.clone(),
        assignees: item.assignees.clone().unwrap_or_default(),
        fields: fields
            .into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(name, value)| TicketField {
                name: name.to_owned(),
                value,
            })
            .collect(),
        description: item.body.clone().unwrap_or_default(),
        comment_count: item
            .comment_count
            .unwrap_or_else(|| u64::try_from(comments.len()).unwrap_or(u64::MAX)),
        comments,
        parent: item.parent.as_ref().map(linked),
        children: item.sub_issues.iter().flatten().map(linked).collect(),
    }
}

/// Run a tracker's program, the first word, in `root`.
fn run(root: &Path, words: &[&str]) -> Said {
    let failed = |stderr: String| Said {
        ok: false,
        stdout: String::new(),
        stderr,
    };
    let Some((program, args)) = words.split_first() else {
        return failed("no program to run".to_owned());
    };
    let mut command = Command::new(program);
    command.args(args).current_dir(root).stdin(Stdio::null());

    match ob_spawn::run(&mut command, &[], READ_LIMIT, ob_spawn::Group::Shared) {
        Err(fault) => failed(fault.to_string()),
        Ok(done) if done.timed_out => failed("the read timed out".to_owned()),
        Ok(done) => Said {
            ok: done.status.success(),
            stdout: String::from_utf8_lossy(&done.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&done.stderr).into_owned(),
        },
    }
}

/// The tickets read so far.
#[derive(Clone)]
pub(crate) struct Tickets(Arc<Cache<TicketDoc>>);

impl Default for Tickets {
    fn default() -> Self {
        Self(Arc::new(Cache::new(Options::default())))
    }
}

impl std::fmt::Debug for Tickets {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("Tickets")
    }
}

impl Tickets {
    async fn program(
        &self,
        root: &Path,
        id: String,
        read: fn(&str, &ob_tickets::Run<'_>) -> Result<TicketDoc, String>,
        force: bool,
    ) -> Result<TicketDoc, String> {
        let root = root.to_path_buf();
        let options = GetOptions::new(FRESH_MS, FRESH_MS);
        let options = if force { options.force() } else { options };
        let fetch = {
            let id = id.clone();
            move || async move {
                tokio::task::spawn_blocking(move || read(&id, &|words| run(&root, words)))
                    .await
                    .map_err(|fault| fault.to_string())?
            }
        };

        let got = self
            .0
            .get(&id, fetch, options)
            .await
            .map_err(|fault| fault.to_string())?;
        // a reload that failed must not pass the old ticket off as new
        match got.error {
            Some(error) if force => Err(error),
            _ => Ok(got.value),
        }
    }
}

async fn read(
    root: &Path,
    tickets: &Tickets,
    gh: Option<&GhHandle>,
    ask: Ask,
    force: bool,
) -> Result<TicketDoc, String> {
    let client = || gh.ok_or_else(|| "the server has no forge access".to_owned());
    match ask {
        Ask::Issue { repo, number } => {
            let gh = client()?;
            gh.item(repo, number, force)
                .await
                .map(|item| issue_doc(&item))
        }
        Ask::Named(id) => match reader(&id) {
            Some(ReadProvider::Program { read, .. }) => {
                tickets.program(root, id, read, force).await
            }
            Some(ReadProvider::Query {
                query,
                document,
                refusal,
            }) => {
                let query = query(&id).ok_or_else(|| refusal(&id).to_owned())?;
                let (asked, read) = (id.clone(), document);
                let readable: Readable = Arc::new(move |reply| read(&asked, reply).is_some());
                let said = client()?.document(query, force, readable).await;
                serde_json::from_str(&said)
                    .ok()
                    .and_then(|reply| document(&id, &reply))
                    .ok_or_else(|| refusal(&id).to_owned())
            }
            None => Err(format!("no reader for {id}")),
        },
    }
}

/// What the route reads with. It needs no forge client, so a tracker with its own program is read without one.
#[derive(Debug, Clone)]
pub(crate) struct TicketHandle {
    root: PathBuf,
    tickets: Tickets,
}

impl TicketHandle {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root,
            tickets: Tickets::default(),
        }
    }
}

pub(crate) async fn answer(
    handle: &TicketHandle,
    gh: Option<&GhHandle>,
    query: Option<&str>,
) -> Reply {
    let TicketHandle { root, tickets } = handle;
    let owned = root.clone();
    let slugs = tokio::task::spawn_blocking(move || repo_slugs(&owned).unwrap_or_default())
        .await
        .unwrap_or_default();
    let repo = query_value(query, "repo");
    let ask = query_value(query, "id").and_then(|id| {
        asked(&id, repo.as_deref(), |name| {
            slugs.get(name).cloned().flatten()
        })
    });
    let Some(ask) = ask else {
        return Reply::json(
            400,
            &json!({ "error": "no ticket, issue or project of that id" }),
        );
    };
    let force = query_value(query, "fresh").as_deref() == Some("1");

    match read(root, tickets, gh, ask, force).await {
        Ok(doc) => Reply::json(200, &serde_json::to_value(doc).unwrap_or_default()),
        Err(error) => Reply::json(502, &json!({ "error": error })),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::key("ENG-12", None, Some(Ask::Named("ENG-12".to_owned())))]
    #[case::slug("7", Some("acme/app"), Some(Ask::Issue { repo: "acme/app".to_owned(), number: 7 }))]
    #[case::registered("#7", Some("app"), Some(Ask::Issue { repo: "acme/app".to_owned(), number: 7 }))]
    #[case::project("/orgs/acme/projects/2", None, Some(Ask::Named("/orgs/acme/projects/2".to_owned())))]
    #[case::dot_repo("7", Some("acme/.dot"), Some(Ask::Issue { repo: "acme/.dot".to_owned(), number: 7 }))]
    #[case::dots("7", Some("acme/.."), None)]
    #[case::draft("DI_a-1", None, Some(Ask::Named("DI_a-1".to_owned())))]
    #[case::draft_words("DI_a b", None, None)]
    #[case::no_repo("7", None, None)]
    #[case::unknown_repo("7", Some("other"), None)]
    #[case::flag_repo("7", Some("-x/y"), None)]
    #[case::flag("--web", None, None)]
    fn reads_only_the_shapes_a_tracker_writes(
        #[case] id: &str,
        #[case] repo: Option<&str>,
        #[case] expected: Option<Ask>,
    ) {
        let slug_of = |name: &str| (name == "app").then(|| "acme/app".to_owned());

        assert_eq!(asked(id, repo, slug_of), expected);
    }
}
