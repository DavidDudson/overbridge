//! The item port over Jira, run through `jira`; field and estimate writes go to its REST API.

use ob_workitem::{
    Edit, ItemFacts, ItemProvider, MAX_ANCESTORS, NewItem, Provider, Ran, Refusal, Settings,
    WorkItem, elements, first_text, named, said,
};
use regress::Regex;
use serde_json::{Value, json};

use crate::jira_fill;
use crate::jira_rest::Rest;
use crate::ticket::{STYLE, Ticket, is_written_key, lineage as lineage_of, page, view};

/// How many comments a ticket view lists when looking for a repeat.
const COMMENT_LIMIT: &str = "50";

pub const ITEMS: ItemProvider = ItemProvider {
    name: "jira",
    style: STYLE,
    check,
    link,
    title,
    item_types,
    assigned,
    default_branch,
    named_in,
    forge_number,
    lineage,
    facts,
    create,
    edit,
    fill_new,
    write_estimate,
    stale,
    is_done,
    parent_of,
    close,
    add_comment,
    reopen,
    comment_item,
    find_by_body,
};

fn check(settings: &Settings) -> Result<(), Refusal> {
    let project = settings.project();

    if !ob_config::is_jira_project(&project.to_uppercase()) {
        return Err(Refusal(format!(
            "project-management.project '{project}': for jira expected a project key like ENG"
        )));
    }

    Ok(())
}

// built from parts: a whole literal trips clippy's formatting-argument lint, and this is a template, not a format string
fn default_branch() -> String {
    ["feat/{id", "}-{slug}"].concat()
}

/// The first ticket key in the branch, else in the title; only `project`'s when it is a bare key.
fn named_in(branch: &str, title: Option<&str>, project: Option<&str>) -> Option<String> {
    let project = project
        .filter(|key| !key.is_empty() && key.chars().all(|found| found.is_ascii_alphanumeric()));
    let key = |text: &str| key_in(text, project);

    key(branch).or_else(|| title.and_then(key))
}

fn key_in(text: &str, project: Option<&str>) -> Option<String> {
    let upper = project.map(str::to_ascii_uppercase);
    let key = upper.as_deref().unwrap_or("[A-Z][A-Z0-9]+");
    let subject = upper
        .as_ref()
        .map_or_else(|| text.to_owned(), |_| text.to_ascii_uppercase());
    let pattern = format!(r"(?:^|[^A-Za-z0-9])({key}-\d+)(?![A-Za-z0-9])");
    let found = Regex::new(&pattern).ok()?.find(&subject)?;

    found
        .group(1)
        .and_then(|span| subject.get(span))
        .map(str::to_owned)
}

const fn forge_number(_id: &str) -> Option<u64> {
    None
}

/// The project uppercased, as a ticket key starts.
fn project_key(provider: &Provider<'_>) -> String {
    provider.project().to_uppercase()
}

/// The web URL of a ticket key, empty without a server URL.
fn url_of(provider: &Provider<'_>, key: &str) -> String {
    page(provider.tickets(), key).unwrap_or_default()
}

fn link(provider: &Provider<'_>, id: &str) -> Result<String, Refusal> {
    page(provider.tickets(), &provider.normalize(id)).ok_or_else(|| {
        Refusal("jira: set project-management.url in overbridge.yml (e.g. https://example.atlassian.net) to build ticket links".to_owned())
    })
}

/// The parsed `jira issue view --raw` of a ticket, none when it cannot be read.
fn ticket(provider: &Provider<'_>, id: &str) -> Option<Value> {
    let said = provider.run("jira", &view(&provider.normalize(id)));

    if !said.ok {
        return None;
    }

    serde_json::from_str(&said.stdout).ok()
}

fn title(provider: &Provider<'_>, id: &str) -> Result<Option<String>, Refusal> {
    let ran = provider.run("jira", &view(&provider.normalize(id)));

    if !ran.ok {
        return provider.absent(id, &ran, &["does not exist", "not found"]);
    }

    Ok(Ticket::parse(&ran.stdout)
        .and_then(|ticket| ticket.summary)
        .filter(|title| !title.is_empty()))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the port's signature: another tracker's read can fail"
)]
fn item_types(provider: &Provider<'_>, id: &str) -> Result<Vec<String>, Refusal> {
    Ok(ticket(provider, id)
        .and_then(|raw| {
            raw.pointer("/fields/issuetype/name")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .into_iter()
        .collect())
}

fn assigned(provider: &Provider<'_>) -> Result<Vec<WorkItem>, Refusal> {
    let jql = format!(
        "project = {} AND assignee = currentUser() AND statusCategory != Done AND issuetype != Epic",
        project_key(provider)
    );
    let said = provider.run("jira", &["issue", "list", "--jql", &jql, "--raw"]);

    if !said.ok {
        return Err(Refusal(format!(
            "jira: listing assigned tickets failed: {}",
            first_text(&said)
        )));
    }
    let rows: Value = serde_json::from_str(if said.stdout.is_empty() {
        "[]"
    } else {
        &said.stdout
    })
    .map_err(|why| format!("jira: listing assigned tickets failed: {why}"))?;

    Ok(elements(&rows)
        .iter()
        .filter_map(|row| {
            let key = row.get("key")?.as_str()?.to_owned();

            Some(WorkItem {
                title: row
                    .pointer("/fields/summary")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                url: url_of(provider, &key),
                id: key,
            })
        })
        .collect())
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the port's signature: another tracker's read can fail"
)]
fn lineage(provider: &Provider<'_>, id: &str) -> Result<Vec<Value>, Refusal> {
    let key = provider.normalize(id);
    let read = |key: &str| {
        let said = provider.run("jira", &view(&provider.normalize(key)));

        said.ok.then(|| Ticket::parse(&said.stdout)).flatten()
    };

    Ok(lineage_of(key, read)
        .into_iter()
        .map(|(key, ticket)| {
            json!({
                "id": key,
                "title": ticket.summary.unwrap_or_default(),
                "status": ticket.status.unwrap_or_default(),
                "url": url_of(provider, &key),
            })
        })
        .collect())
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the port's signature: another tracker's read can fail"
)]
fn facts(provider: &Provider<'_>, id: &str) -> Result<Option<ItemFacts>, Refusal> {
    Ok(ticket_facts(provider, id))
}

fn ticket_facts(provider: &Provider<'_>, id: &str) -> Option<ItemFacts> {
    let key = provider.normalize(id);
    let raw = ticket(provider, &key)?;
    let text = |pointer: &str| {
        raw.pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let labels = raw
        .pointer("/fields/labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|label| label.as_str().map(str::to_owned))
        .collect();

    let fields = named(
        raw.get("fields")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(name, value)| (name.as_str(), value)),
    );

    let (ancestors, complete) = ticket_ancestors(provider, text("/fields/parent/key"), &[key]);

    Some(ItemFacts {
        fields,
        priority: text("/fields/priority/name").unwrap_or_default(),
        labels,
        ancestors,
        complete,
    })
}

/// `parent` and the keys above it, nearest first; each ticket names its parent, so an unreadable ticket still counts.
fn ticket_ancestors(
    provider: &Provider<'_>,
    parent: Option<String>,
    seen: &[String],
) -> (Vec<String>, bool) {
    let Some(key) = parent.filter(|found| !seen.contains(found) && seen.len() <= MAX_ANCESTORS)
    else {
        return (Vec::new(), true);
    };
    let read = ticket(provider, &key);
    let above = read.as_ref().and_then(|raw| {
        raw.pointer("/fields/parent/key")
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    let mut path = seen.to_vec();

    path.push(key.clone());
    let mut found = vec![key];

    let (higher, complete) = ticket_ancestors(provider, above, &path);
    found.extend(higher);

    (found, complete && read.is_some())
}

/// File `item`; jira-cli links the parent itself.
fn create(provider: &Provider<'_>, item: &NewItem) -> Result<WorkItem, Refusal> {
    let kind = provider
        .block()
        .get("issueType")
        .and_then(Value::as_str)
        .unwrap_or("Task");
    let parent = item.parent.as_deref().map(|id| provider.normalize(id));
    let project = project_key(provider);
    let mut args: Vec<&str> = vec![
        "issue",
        "create",
        "-p",
        &project,
        "-t",
        kind,
        "-s",
        &item.title,
        "-b",
        &item.body,
        "--no-input",
    ];

    for label in &item.labels {
        args.push("-l");
        args.push(label);
    }

    if let Some(parent) = &parent {
        args.push("-P");
        args.push(parent);
    }
    let created = provider.run("jira", &args);

    if !created.ok {
        return Err(Refusal(format!(
            "jira: creating the ticket failed: {}",
            said(&created)
        )));
    }
    // jira-cli prints the new ticket's browse URL on the last line
    let key = trailing_key(&created.stdout).ok_or_else(|| {
        Refusal(format!(
            "jira: jira-cli created a ticket but printed no key: {}",
            created.stdout
        ))
    })?;

    Ok(WorkItem {
        id: key.to_owned(),
        title: item.title.clone(),
        url: url_of(provider, key),
    })
}

/// The key a ticket URL or line ends with: `[A-Z][A-Z0-9_]*-\d+` after a word boundary, then only whitespace.
fn trailing_key(text: &str) -> Option<&str> {
    let text = text.trim_end();
    let digits = text.bytes().rev().take_while(u8::is_ascii_digit).count();
    let (head, _) = text.split_at(text.len().checked_sub(digits)?);
    let word = head.strip_suffix('-')?;
    let start = word
        .bytes()
        .rposition(|byte| !(byte.is_ascii_alphanumeric() || byte == b'_'))
        .map_or(0, |at| at.saturating_add(1));

    text.get(start..).filter(|key| is_written_key(key))
}

fn edit(provider: &Provider<'_>, id: &str, edit: &Edit) -> Result<(), Refusal> {
    let ticket = provider.normalize(id);
    let what = format!("jira: updating {ticket} failed");
    let assignee = ticket_assignee(provider, id, edit)?;
    // jira-cli removes a label named with a leading `-`
    let removed: Vec<String> = edit
        .remove_labels
        .iter()
        .map(|name| format!("-{name}"))
        .collect();
    let changes: Vec<&str> = edit
        .title
        .iter()
        .flat_map(|title| ["-s", title])
        .chain(edit.body.iter().flat_map(|body| ["-b", body]))
        .chain(
            edit.add_labels
                .iter()
                .chain(&removed)
                .flat_map(|label| ["-l", label]),
        )
        .collect();

    if !changes.is_empty() {
        let args: Vec<&str> = ["issue", "edit", &ticket]
            .into_iter()
            .chain(changes)
            .chain(["--no-input"])
            .collect();
        provider.wrote("jira", &args, &what)?;
    }
    assignee.map_or(Ok(()), |who| {
        provider.wrote("jira", &["issue", "assign", &ticket, &who], &what)
    })
}

/// `name`, with `@me` read as the signed-in Jira login.
fn jira_login(provider: &Provider<'_>, name: &str) -> Result<String, Refusal> {
    if name != "@me" {
        return Ok(name.to_owned());
    }
    let said = provider.run("jira", &["me"]);

    if said.ok {
        Ok(said.stdout)
    } else {
        Err(Refusal("jira: cannot read your login".to_owned()))
    }
}

/// Who `edit` leaves on a Jira ticket, which holds one assignee; `x` unassigns, none keeps it.
fn ticket_assignee(
    provider: &Provider<'_>,
    id: &str,
    edit: &Edit,
) -> Result<Option<String>, Refusal> {
    match (
        edit.add_assignees.as_slice(),
        edit.remove_assignees.as_slice(),
    ) {
        ([], []) => Ok(None),
        ([], removed) => {
            let removed = removed
                .iter()
                .map(|name| jira_login(provider, name))
                .collect::<Result<Vec<_>, _>>()?;
            let ticket = ticket(provider, id)
                .ok_or_else(|| Refusal("jira: cannot read the assignee".to_owned()))?;
            let held = ["name", "displayName", "emailAddress"]
                .iter()
                .filter_map(|key| ticket.pointer(&format!("/fields/assignee/{key}"))?.as_str())
                .any(|held| removed.iter().any(|name| name.eq_ignore_ascii_case(held)));

            Ok(held.then(|| "x".to_owned()))
        }
        ([who], _) => jira_login(provider, who).map(Some),
        _ => Err(Refusal("jira: a ticket takes one assignee".to_owned())),
    }
}

fn fill_new(provider: &Provider<'_>, id: &str) -> Vec<String> {
    let sync = provider
        .block()
        .get("sync")
        .filter(|sync| sync.get("fields").is_some() || sync.get("labels").is_some());

    sync.map_or_else(Vec::new, |sync| {
        Rest::load(&|key: &str| std::env::var(key).ok())
            .and_then(|rest| jira_fill::fill(&rest, id, sync, rest.board()))
            .unwrap_or_else(|why| vec![why])
    })
}

fn write_estimate(provider: &Provider<'_>, id: &str, value: &str) -> Result<String, Refusal> {
    let field = provider
        .block()
        .pointer("/sync/estimateField")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            Refusal("project-management.sync.estimate-field is not set for jira".to_owned())
        })?;

    Rest::load(&|key: &str| std::env::var(key).ok())
        .and_then(|rest| jira_fill::write_estimate(&rest, &provider.normalize(id), field, value))
        .map(|answer| answer.to_string())
        .map_err(Refusal)
}

const fn stale(_provider: &Provider<'_>, _ids: &[&str]) -> Option<String> {
    None
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the port's signature: another tracker's read can fail"
)]
fn is_done(provider: &Provider<'_>, id: &str) -> Result<bool, Refusal> {
    Ok(ticket(provider, id).is_some_and(|raw| {
        raw.pointer("/fields/status/statusCategory/key")
            .and_then(Value::as_str)
            == Some("done")
    }))
}

fn parent_of(provider: &Provider<'_>, id: &str) -> Result<Option<String>, Refusal> {
    let raw = ticket(provider, id)
        .ok_or_else(|| Refusal(format!("jira: reading {} failed", provider.normalize(id))))?;

    Ok(raw
        .pointer("/fields/parent/key")
        .and_then(Value::as_str)
        .map(str::to_owned))
}

/// Close the ticket. Jira cannot list transitions, so the target state is the common one `Done`.
fn close(provider: &Provider<'_>, id: &str) -> Result<(), Refusal> {
    let ticket = provider.normalize(id);

    provider.wrote(
        "jira",
        &["issue", "move", &ticket, "Done"],
        &format!("jira: moving {ticket} to Done failed"),
    )
}

fn add_comment(provider: &Provider<'_>, id: &str, text: &str) -> Result<(), Refusal> {
    let ticket = provider.normalize(id);

    provider.wrote(
        "jira",
        &["issue", "comment", "add", "--no-input", "--", &ticket, text],
        &format!("jira: commenting on {ticket} failed"),
    )
}

/// Move the ticket to `status`, `To Do` when unset.
fn reopen(provider: &Provider<'_>, id: &str, status: Option<&str>) -> Result<(), Refusal> {
    let ticket = provider.normalize(id);
    let target = status.unwrap_or("To Do");

    provider.wrote(
        "jira",
        &["issue", "move", &ticket, target],
        &format!("jira: moving {ticket} to {target} failed"),
    )
}

fn comment_item(provider: &Provider<'_>, id: &str, text: &str) -> Result<bool, Refusal> {
    let ticket = provider.normalize(id);

    provider.comment_once(
        "jira",
        &[
            "issue",
            "view",
            &ticket,
            "--comments",
            COMMENT_LIMIT,
            "--plain",
        ],
        &["issue", "comment", "add", &ticket, text, "--no-input"],
        text,
        &format!("jira: commenting on {ticket} failed"),
    )
}

fn find_by_body(provider: &Provider<'_>, phrase: &str) -> Result<Option<WorkItem>, Refusal> {
    let cleaned: String = phrase
        .chars()
        .filter(|ch| !matches!(ch, '"' | '\\'))
        .collect();
    let jql = format!(
        "project = {} AND text ~ \"\\\"{cleaned}\\\"\"",
        project_key(provider)
    );
    let ran = provider.run("jira", &["issue", "list", "--jql", &jql, "--raw"]);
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
        let viewed = provider.run("jira", &view(key));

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
                url: url_of(provider, key),
            }));
        }
    }

    Ok(None)
}

fn failure(what: &str, ran: &Ran) -> Refusal {
    Refusal(format!("{what}: {}", said(ran)))
}
