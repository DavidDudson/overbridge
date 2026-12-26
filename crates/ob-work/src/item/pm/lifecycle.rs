//! Provider lifecycle calls (closed?, parent, close, comment, find by body phrase), each one `gh` or `jira` command.

use serde_json::Value;

use super::write::said;
use super::{Kind, Provider, Ran, Refusal, WorkItem, is_digits};

/// How many items a GitHub body search lists at most.
const SEARCH_LIMIT: &str = "5";

/// How many comments a Jira ticket view lists when looking for a repeat.
const COMMENT_LIMIT: &str = "50";

/// The issue number in `id`, for a `gh` argument: anything but digits could be read as a flag or another issue.
fn issue_number(id: &str) -> Result<String, Refusal> {
    let bare = id.strip_prefix('#').unwrap_or(id);

    if is_digits(bare) {
        Ok(bare.to_owned())
    } else {
        Err(Refusal(format!("github: '{id}' is not an issue number")))
    }
}

/// Whether `listing` has a line equal to the single-line `text`.
fn has_comment_line(listing: &str, text: &str) -> bool {
    let wanted = text.trim();

    !wanted.contains('\n') && listing.lines().any(|line| line.trim() == wanted)
}

/// The number at the end of an issue API URL of `repo`, none for another repo's or a malformed URL.
fn own_issue_number(url: &str, repo: &str) -> Option<String> {
    let (head, number) = url.rsplit_once("/issues/")?;
    let (_, owner_repo) = head.rsplit_once("/repos/")?;

    (is_digits(number)
        && ob_ws::is_owner_repo(owner_repo)
        && owner_repo.to_lowercase() == repo.to_lowercase())
    .then(|| number.to_owned())
}

fn failure(what: &str, ran: &Ran) -> Refusal {
    Refusal(format!("{what}: {}", said(ran)))
}

/// Whether the item is closed; an item that cannot be read is not.
pub(crate) fn is_done(provider: &Provider<'_>, id: &str) -> Result<bool, Refusal> {
    match provider.settings.kind {
        Kind::Github => {
            let repo = provider.repo()?;
            let ran = provider.cli.run(
                "gh",
                &[
                    "issue",
                    "view",
                    &provider.normalize(id),
                    "-R",
                    &repo,
                    "--json",
                    "state",
                    "-q",
                    ".state",
                ],
            );

            Ok(ran.ok && ran.stdout == "CLOSED")
        }
        Kind::Jira => Ok(provider.ticket(id).is_some_and(|raw| {
            raw.pointer("/fields/status/statusCategory/key")
                .and_then(Value::as_str)
                == Some("done")
        })),
    }
}

/// The item's parent in this tracker. An unreadable item is an error: answering "no parent" would file a gap with none.
pub(crate) fn parent_of(provider: &Provider<'_>, id: &str) -> Result<Option<String>, Refusal> {
    match provider.settings.kind {
        Kind::Github => issue_parent(provider, id),
        Kind::Jira => {
            let raw = provider.ticket(id).ok_or_else(|| {
                Refusal(format!("jira: reading {} failed", provider.normalize(id)))
            })?;

            Ok(raw
                .pointer("/fields/parent/key")
                .and_then(Value::as_str)
                .map(str::to_owned))
        }
    }
}

fn issue_parent(provider: &Provider<'_>, id: &str) -> Result<Option<String>, Refusal> {
    let number = issue_number(id)?;
    let repo = provider.repo()?;
    let ran = provider
        .cli
        .run("gh", &["api", &format!("repos/{repo}/issues/{number}")]);

    if !ran.ok || ran.stdout.is_empty() {
        let why = if said(&ran).is_empty() {
            "gh printed nothing"
        } else {
            said(&ran)
        };

        return Err(Refusal(format!("github: reading #{number} failed: {why}")));
    }
    let issue: Value = serde_json::from_str(&ran.stdout)
        .map_err(|why| Refusal(format!("github: reading #{number} failed: {why}")))?;

    // creating an item attaches a sub-issue by number inside this repo, so a parent in another repo can't be reused
    Ok(issue
        .get("parent_issue_url")
        .and_then(Value::as_str)
        .and_then(|url| own_issue_number(url, &repo)))
}

/// Close the item. Jira cannot list transitions, so the target state is the common one `Done`.
pub(crate) fn close_item(provider: &Provider<'_>, id: &str) -> Result<(), Refusal> {
    let (ran, what) = match provider.settings.kind {
        Kind::Github => {
            let number = issue_number(id)?;
            let repo = provider.repo()?;

            (
                provider
                    .cli
                    .run("gh", &["issue", "close", &number, "-R", &repo]),
                format!("github: closing #{number} failed"),
            )
        }
        Kind::Jira => {
            let ticket = provider.normalize(id);

            (
                provider
                    .cli
                    .run("jira", &["issue", "move", &ticket, "Done"]),
                format!("jira: moving {ticket} to Done failed"),
            )
        }
    };

    if ran.ok {
        Ok(())
    } else {
        Err(failure(&what, &ran))
    }
}

/// Add `text` as a new comment.
pub(crate) fn add_comment(provider: &Provider<'_>, id: &str, text: &str) -> Result<(), Refusal> {
    match provider.settings.kind {
        Kind::Github => {
            let number = issue_number(id)?;
            let repo = provider.repo()?;

            provider.wrote(
                "gh",
                &["issue", "comment", &number, "-R", &repo, "--body", text],
                &format!("github: commenting on #{number} failed"),
            )
        }
        Kind::Jira => {
            let ticket = provider.normalize(id);

            provider.wrote(
                "jira",
                &["issue", "comment", "add", "--no-input", "--", &ticket, text],
                &format!("jira: commenting on {ticket} failed"),
            )
        }
    }
}

/// Open a closed item again. Jira moves it to `status`, `To Do` when unset.
pub(crate) fn reopen_item(
    provider: &Provider<'_>,
    id: &str,
    status: Option<&str>,
) -> Result<(), Refusal> {
    match provider.settings.kind {
        Kind::Github => {
            let number = issue_number(id)?;
            let repo = provider.repo()?;

            provider.wrote(
                "gh",
                &["issue", "reopen", &number, "-R", &repo],
                &format!("github: reopening #{number} failed"),
            )
        }
        Kind::Jira => {
            let ticket = provider.normalize(id);
            let target = status.unwrap_or("To Do");

            provider.wrote(
                "jira",
                &["issue", "move", &ticket, target],
                &format!("jira: moving {ticket} to {target} failed"),
            )
        }
    }
}

/// Comment on the item unless a line of its comments already says `text`; whether a comment was added.
pub(crate) fn comment_item(provider: &Provider<'_>, id: &str, text: &str) -> Result<bool, Refusal> {
    let (listed, added, what) = match provider.settings.kind {
        Kind::Github => {
            let number = issue_number(id)?;
            let repo = provider.repo()?;

            (
                provider.cli.run(
                    "gh",
                    &[
                        "issue",
                        "view",
                        &number,
                        "-R",
                        &repo,
                        "--json",
                        "comments",
                        "-q",
                        ".comments[].body",
                    ],
                ),
                vec![
                    "issue".to_owned(),
                    "comment".to_owned(),
                    number.clone(),
                    "-R".to_owned(),
                    repo,
                    "--body".to_owned(),
                    text.to_owned(),
                ],
                format!("github: commenting on #{number} failed"),
            )
        }
        Kind::Jira => {
            let ticket = provider.normalize(id);

            (
                provider.cli.run(
                    "jira",
                    &[
                        "issue",
                        "view",
                        &ticket,
                        "--comments",
                        COMMENT_LIMIT,
                        "--plain",
                    ],
                ),
                vec![
                    "issue".to_owned(),
                    "comment".to_owned(),
                    "add".to_owned(),
                    ticket.clone(),
                    text.to_owned(),
                    "--no-input".to_owned(),
                ],
                format!("jira: commenting on {ticket} failed"),
            )
        }
    };

    if listed.ok && has_comment_line(&listed.stdout, text) {
        return Ok(false);
    }
    let refs: Vec<&str> = added.iter().map(String::as_str).collect();
    let program = match provider.settings.kind {
        Kind::Github => "gh",
        Kind::Jira => "jira",
    };
    let ran = provider.cli.run(program, &refs);

    if ran.ok {
        Ok(true)
    } else {
        Err(failure(&what, &ran))
    }
}

/// The item whose body holds `phrase`, none when there is none.
pub(crate) fn find_by_body(
    provider: &Provider<'_>,
    phrase: &str,
) -> Result<Option<WorkItem>, Refusal> {
    match provider.settings.kind {
        Kind::Github => find_issue(provider, phrase),
        Kind::Jira => find_ticket(provider, phrase),
    }
}

fn find_issue(provider: &Provider<'_>, phrase: &str) -> Result<Option<WorkItem>, Refusal> {
    let repo = provider.repo()?;
    let ran = provider.cli.run(
        "gh",
        &[
            "issue",
            "list",
            "-R",
            &repo,
            "--state",
            "all",
            "--limit",
            SEARCH_LIMIT,
            "--search",
            &format!("\"{phrase}\" in:body"),
            "--json",
            "number,title,url,body",
        ],
    );

    if !ran.ok {
        return Err(failure(
            &format!("github: searching for '{phrase}' failed"),
            &ran,
        ));
    }
    let rows: Value = serde_json::from_str(if ran.stdout.is_empty() {
        "[]"
    } else {
        &ran.stdout
    })
    .unwrap_or(Value::Null);
    let hit = rows.as_array().and_then(|list| {
        list.iter().find(|row| {
            row.get("body")
                .and_then(Value::as_str)
                .is_some_and(|body| body.contains(phrase))
        })
    });

    Ok(hit.and_then(|row| {
        Some(WorkItem {
            id: row.get("number")?.as_number()?.to_string(),
            title: row.get("title")?.as_str()?.to_owned(),
            url: row.get("url")?.as_str()?.to_owned(),
        })
    }))
}

fn find_ticket(provider: &Provider<'_>, phrase: &str) -> Result<Option<WorkItem>, Refusal> {
    let cleaned: String = phrase
        .chars()
        .filter(|ch| !matches!(ch, '"' | '\\'))
        .collect();
    let jql = format!(
        "project = {} AND text ~ \"\\\"{cleaned}\\\"\"",
        provider.key
    );
    let ran = provider
        .cli
        .run("jira", &["issue", "list", "--jql", &jql, "--raw"]);
    let what = format!("jira: searching for '{phrase}' failed");

    if !ran.ok {
        return Err(failure(&what, &ran));
    }
    let rows: Value = serde_json::from_str(if ran.stdout.is_empty() {
        "[]"
    } else {
        &ran.stdout
    })
    .map_err(|why| Refusal(format!("{what}: {why}")))?;

    // `text ~` is a fuzzy search: keep only a ticket whose own fields hold the phrase
    for row in rows.as_array().map_or_default(Vec::as_slice) {
        let Some(key) = row.get("key").and_then(Value::as_str) else {
            continue;
        };
        let viewed = provider.cli.run("jira", &["issue", "view", key, "--raw"]);

        // a failed read must stop the step: "not found" would file the gap again
        if !viewed.ok {
            return Err(failure(&format!("jira: reading {key} failed"), &viewed));
        }

        if viewed.stdout.contains(phrase) {
            return Ok(Some(WorkItem {
                id: key.to_owned(),
                title: row
                    .pointer("/fields/summary")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                url: provider.browse(key),
            }));
        }
    }

    Ok(None)
}
