//! `GET /view/ticket?id=<id>&repo=<repo>`: one Jira ticket, GitHub issue or project, as the reader draws it.
//! GitHub reads come from the item store and Jira reads from a cache here. Every string it holds is tracker text.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ob_cache::{Cache, GetOptions, Options};
use ob_gh::GhItem;
use ob_proto::gui::{TicketComment, TicketDoc, TicketField, TicketLink};
use ob_tickets::{jira, jira_doc, project};
use serde_json::json;

use crate::gh_run::{GhHandle, query_value};
use crate::handler::Reply;
use crate::watch_stacks::repo_slugs;

pub(crate) const PATH: &str = "/view/ticket";

const JIRA_LIMIT: Duration = Duration::from_secs(60);
const FRESH_MS: i64 = 60_000;

#[derive(Debug, PartialEq, Eq)]
enum Ask {
    Jira(String),
    Project(String),
    Draft(String),
    Issue { repo: String, number: u64 },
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
        Err(_) if jira::is_key(id) => Some(Ask::Jira(id.to_owned())),
        Err(_) if project::is_draft(id) => Some(Ask::Draft(id.to_owned())),
        Err(_) => project::named(id)
            .filter(|(login, _)| plain(login))
            .map(|_| Ask::Project(id.to_owned())),
    }
}

fn issue_doc(item: &GhItem) -> TicketDoc {
    let linked = |other: &ob_gh::ItemRef| TicketLink {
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
            ob_gh::ItemKind::Issue => "Issue",
            ob_gh::ItemKind::Pr => "Pull request",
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

/// A ticket with its subtasks and the tickets under it. `run` runs `jira` with the words it is given.
async fn jira_ticket<Run, Said>(key: &str, run: Run) -> Result<TicketDoc, String>
where
    Run: Fn(Vec<String>) -> Said,
    Said: Future<Output = Result<String, String>>,
{
    let words = |all: &[&str]| all.iter().map(|&word| word.to_owned()).collect::<Vec<_>>();
    let said = run(words(&jira::view(key))).await?;
    let doc = jira_doc::document(&said).ok_or_else(|| format!("jira: no ticket {key}"))?;
    // jira-cli exits non-zero when nothing matches, so a failed list is no children.
    let under = run(words(&[
        "issue",
        "list",
        "--jql",
        &format!("parent = {key}"),
        "--raw",
        "-p",
        key.split_once('-').map_or(key, |(project, _)| project),
    ]))
    .await
    .map_or_default(|said| jira_doc::links(&said));
    let extra: Vec<TicketLink> = under
        .into_iter()
        .filter(|link| doc.children.iter().all(|held| held.id != link.id))
        .collect();

    Ok(TicketDoc {
        children: doc.children.iter().cloned().chain(extra).collect(),
        ..doc
    })
}

async fn run_jira(root: PathBuf, words: Vec<String>) -> Result<String, String> {
    let child = tokio::process::Command::new("jira")
        .args(&words)
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(JIRA_LIMIT, child).await {
        Err(_elapsed) => Err("jira: the read timed out".to_owned()),
        Ok(Err(fault)) => Err(format!("jira: {fault}")),
        Ok(Ok(out)) if !out.status.success() => Err(format!(
            "jira: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Ok(Ok(out)) => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
    }
}

/// The Jira tickets read so far.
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
    async fn jira(&self, root: &Path, key: String, force: bool) -> Result<TicketDoc, String> {
        let root = root.to_path_buf();
        let options = GetOptions::new(FRESH_MS, FRESH_MS);
        let options = if force { options.force() } else { options };
        let fetch = {
            let key = key.clone();
            move || async move { jira_ticket(&key, |words| run_jira(root.clone(), words)).await }
        };

        let got = self
            .0
            .get(&key, fetch, options)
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
    let github = || gh.ok_or_else(|| "the server has no GitHub access".to_owned());
    match ask {
        Ask::Jira(key) => tickets.jira(root, key, force).await,
        Ask::Issue { repo, number } => {
            let gh = github()?;
            gh.item(repo, number, force)
                .await
                .map(|item| issue_doc(&item))
        }
        Ask::Draft(id) => {
            let said = github()?.raw(project::draft_query(&id), force).await;
            serde_json::from_str(&said)
                .ok()
                .and_then(|reply| project::draft_document(&id, &reply))
                .ok_or_else(|| "GitHub could not read the draft item".to_owned())
        }
        Ask::Project(path) => {
            let (login, number) =
                project::named(&path).ok_or_else(|| format!("not a project: {path}"))?;
            let said = github()?.raw(project::query(login, number), force).await;
            serde_json::from_str(&said)
                .ok()
                .and_then(|reply| project::document(&path, &reply))
                .ok_or_else(|| {
                    "GitHub could not read the project; the token may lack the read:project scope"
                        .to_owned()
                })
        }
    }
}

/// What the route reads with. It needs no GitHub client, so Jira tickets are served without one.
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
    #[case::jira("ENG-12", None, Some(Ask::Jira("ENG-12".to_owned())))]
    #[case::slug("7", Some("acme/app"), Some(Ask::Issue { repo: "acme/app".to_owned(), number: 7 }))]
    #[case::registered("#7", Some("app"), Some(Ask::Issue { repo: "acme/app".to_owned(), number: 7 }))]
    #[case::project("/orgs/acme/projects/2", None, Some(Ask::Project("/orgs/acme/projects/2".to_owned())))]
    #[case::dot_repo("7", Some("acme/.github"), Some(Ask::Issue { repo: "acme/.github".to_owned(), number: 7 }))]
    #[case::dots("7", Some("acme/.."), None)]
    #[case::draft("DI_a-1", None, Some(Ask::Draft("DI_a-1".to_owned())))]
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

    #[tokio::test]
    async fn a_jira_ticket_gains_the_tickets_under_it_once() {
        let run = |words: Vec<String>| async move {
            let sub = r#"{"key":"ENG-2","fields":{"summary":"Sub","status":{"name":"Done"}}}"#;
            Ok(match words.get(1).map(String::as_str) {
                Some("view") => format!(r#"{{"key":"ENG-1","fields":{{"subtasks":[{sub}]}}}}"#),
                _ => format!(
                    r#"[{sub},{{"key":"ENG-3","fields":{{"summary":"Story","status":{{"name":"Done"}}}}}}]"#
                ),
            })
        };

        let doc = jira_ticket("ENG-1", run).await.unwrap_or_default();

        let ids: Vec<&str> = doc.children.iter().map(|child| child.id.as_str()).collect();
        assert_eq!(ids, ["ENG-2", "ENG-3"]);
    }
}
