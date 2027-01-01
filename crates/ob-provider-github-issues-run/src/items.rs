//! The item port over GitHub Issues, run through `gh`.

use ob_ids::RepoSlug;
use ob_tickets::is_digits;
use ob_workitem::{
    Edit, ItemFacts, ItemProvider, MAX_ANCESTORS, NewItem, Provider, Ran, Refusal, Settings,
    WorkItem, elements, first_text, named, said,
};
use regress::Regex;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use url::Url;

use crate::issues::{
    self, Issue, STYLE, issue_path, issue_url, issue_view, number as issue_number,
};

/// How many items a body search lists at most.
const SEARCH_LIMIT: &str = "5";

pub const ITEMS: ItemProvider = ItemProvider {
    name: "github",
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

    if !ob_config::is_owner_repo(project) && !is_digits(project) {
        return Err(Refusal(format!(
            "project-management.project '{project}': for github expected 'owner/repo' or a project number"
        )));
    }

    if let Some(template) = settings.branch().filter(|text| !text.is_empty())
        && !ob_config::template_fits(template)
    {
        return Err(Refusal(format!(
            "project-management.branch '{template}': for github, {{number}} must start the name or follow '/' or '#', and be followed by '-' or the end"
        )));
    }

    Ok(())
}

// built from parts: a whole literal trips clippy's formatting-argument lint, and this is a template, not a format string
fn default_branch() -> String {
    ["{number", "}-{slug}"].concat()
}

/// The number at the start of the branch or after `/` or `#`, then `-` or the end; else the `#<number>` of the title.
fn named_in(branch: &str, title: Option<&str>, _project: Option<&str>) -> Option<String> {
    first_group(r"(?:^|[/#])(\d{1,7})(?:-|$)", branch)
        .or_else(|| title.and_then(|title| first_group(r"#(\d{1,7})\b", title)))
}

fn first_group(pattern: &str, text: &str) -> Option<String> {
    let found = Regex::new(pattern).ok()?.find(text)?;

    found
        .group(1)
        .and_then(|span| text.get(span))
        .map(str::to_owned)
}

fn forge_number(id: &str) -> Option<u64> {
    is_digits(id).then(|| issues::issue_number(id)).flatten()
}

fn link(provider: &Provider<'_>, id: &str) -> Result<String, Refusal> {
    Ok(issue_url(&issues::repo(provider)?, &provider.normalize(id)))
}

/// None when `said` shows there is no such issue; else why it could not be read.
fn absent(provider: &Provider<'_>, id: &str, ran: &Ran) -> Result<Option<String>, Refusal> {
    provider.absent(id, ran, &["could not resolve to a", "http 404"])
}

fn title(provider: &Provider<'_>, id: &str) -> Result<Option<String>, Refusal> {
    let repo = issues::repo(provider)?;
    let number = provider.normalize(id);
    let ran = provider.run("gh", &issue_view(&number, &repo, "title", ".title"));

    if ran.ok && !ran.stdout.is_empty() {
        return Ok(Some(ran.stdout));
    }

    absent(provider, id, &ran)
}

fn item_types(provider: &Provider<'_>, id: &str) -> Result<Vec<String>, Refusal> {
    let repo = issues::repo(provider)?;
    let number = provider.normalize(id);
    let ran = provider.run(
        "gh",
        &issue_view(&number, &repo, "labels", ".labels[].name"),
    );

    Ok(if ran.ok {
        ran.stdout
            .split('\n')
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    })
}

fn assigned(provider: &Provider<'_>) -> Result<Vec<WorkItem>, Refusal> {
    let repo = issues::repo(provider)?;
    let owner = repo.split('/').next().unwrap_or_default();
    let search = if is_digits(provider.project()) {
        format!("assignee:@me project:{owner}/{}", provider.project())
    } else {
        "assignee:@me".to_owned()
    };
    let said = provider.run(
        "gh",
        &[
            "issue",
            "list",
            "-R",
            &repo,
            "--state",
            "open",
            "--limit",
            "100",
            "--search",
            &search,
            "--json",
            "number,title,url",
        ],
    );

    if !said.ok {
        return Err(Refusal(format!(
            "github: listing assigned issues failed: {}",
            first_text(&said)
        )));
    }
    let rows: Value = serde_json::from_str(if said.stdout.is_empty() {
        "[]"
    } else {
        &said.stdout
    })
    .map_err(|why| format!("github: listing assigned issues failed: {why}"))?;

    Ok(elements(&rows)
        .iter()
        .map(|row| WorkItem {
            id: row.get("number").map_or_default(ToString::to_string),
            title: string_at(row, "title"),
            url: string_at(row, "url"),
        })
        .collect())
}

fn lineage(provider: &Provider<'_>, id: &str) -> Result<Vec<Value>, Refusal> {
    let Some(number) = issue_number(id) else {
        return Ok(Vec::new());
    };
    let repo = issues::repo(provider)?;
    let said = provider.run("gh", &["api", &issue_path(&repo, number)]);

    if !said.ok || said.stdout.is_empty() {
        return Ok(Vec::new());
    }
    let issue = serde_json::from_str::<Value>(&said.stdout)
        .ok()
        .and_then(|raw| Issue::from_rest(&raw));

    Ok(issue
        .map(|issue| {
            let url = issue.url.unwrap_or_else(|| issue_url(&repo, number));

            json!({"id": number, "title": issue.title, "status": issue.state, "url": url})
        })
        .into_iter()
        .collect())
}

/// An issue (not a pull request) from the REST API, none when it cannot be read.
fn rest_issue(provider: &Provider<'_>, path: &str) -> Option<Value> {
    let said = provider.run("gh", &["api", path]);

    if !said.ok || said.stdout.is_empty() {
        return None;
    }
    let issue: Value = serde_json::from_str(&said.stdout).ok()?;

    (issue.is_object() && issue.get("pull_request").is_none()).then_some(issue)
}

fn facts(provider: &Provider<'_>, id: &str) -> Result<Option<ItemFacts>, Refusal> {
    let Some(number) = issue_number(id) else {
        return Ok(None);
    };
    let repo = issues::repo(provider)?;
    let Some(issue) = rest_issue(provider, &issue_path(&repo, number)) else {
        return Ok(None);
    };
    let labels = issue
        .get("labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|label| label.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let own = format!("{repo}#{number}").to_lowercase();

    let (fields, all_fields) = issue_fields(provider, &issue_path(&repo, number), &issue);
    let (ancestors, all_above) = issue_ancestors(provider, &issue, &[own]);

    Ok(Some(ItemFacts {
        fields,
        priority: String::new(),
        labels,
        ancestors,
        complete: all_fields && all_above,
    }))
}

/// The `owner/repo#n` ids of the issues above `issue`, nearest first, lowercased; `seen` starts with the item itself.
fn issue_ancestors(provider: &Provider<'_>, issue: &Value, seen: &[String]) -> (Vec<String>, bool) {
    let Some((owner_repo, number)) = issue
        .get("parent_issue_url")
        .and_then(Value::as_str)
        .and_then(issue_api_target)
    else {
        return (Vec::new(), true);
    };

    if seen.len() > MAX_ANCESTORS {
        return (Vec::new(), true);
    }
    let parent_id = format!("{owner_repo}#{number}").to_lowercase();

    if seen.contains(&parent_id) {
        return (Vec::new(), true);
    }
    let mut above = vec![parent_id.clone()];
    let Some(parent) = rest_issue(provider, &format!("repos/{owner_repo}/issues/{number}")) else {
        return (above, false);
    };
    let mut path = seen.to_vec();

    path.push(parent_id);
    let (higher, complete) = issue_ancestors(provider, &parent, &path);
    above.extend(higher);

    (above, complete)
}

/// An issue's `type`, `milestone` and issue fields. The field endpoint is read only when the issue has values, since it names them.
fn issue_fields(
    provider: &Provider<'_>,
    path: &str,
    issue: &Value,
) -> (BTreeMap<String, Vec<String>>, bool) {
    let has_values = issue
        .get("issue_field_values")
        .and_then(Value::as_array)
        .is_some_and(|values| !values.is_empty());
    let read: Option<Vec<Value>> = if has_values {
        let said = provider.run("gh", &["api", &format!("{path}/issue-field-values")]);

        said.ok
            .then(|| serde_json::from_str(&said.stdout).ok())
            .flatten()
    } else {
        Some(Vec::new())
    };
    let complete = read.is_some();
    let listed = read.unwrap_or_default();
    let own = listed.iter().filter_map(|field| {
        let name = field.get("issue_field_name")?.as_str()?;
        let value = ["multi_select_options", "single_select_option", "value"]
            .iter()
            .find_map(|key| field.get(*key).filter(|found| !found.is_null()))?;

        Some((name, value))
    });
    let builtin = ["type", "milestone"]
        .into_iter()
        .filter_map(|key| Some((key, issue.get(key)?)));

    (named(builtin.chain(own)), complete)
}

/// The `owner/repo` and number a GitHub issue API URL ends in.
fn issue_api_target(url: &str) -> Option<(String, String)> {
    let page = Url::parse(url).ok()?;
    let mut parts = page.path_segments()?.rev();
    let (number, kind, name, owner, root) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    let slug = format!("{owner}/{name}").parse::<RepoSlug>().ok()?;

    (kind == "issues" && root == "repos" && is_digits(number))
        .then(|| (slug.to_string(), number.to_owned()))
}

/// File the issue; its parent, when it has one, is linked after it exists.
fn create(provider: &Provider<'_>, item: &NewItem) -> Result<WorkItem, Refusal> {
    let repo = issues::repo(provider)?;
    let mut args: Vec<&str> = vec![
        "issue",
        "create",
        "-R",
        &repo,
        "--title",
        &item.title,
        "--body",
        &item.body,
    ];

    for label in &item.labels {
        args.push("--label");
        args.push(label);
    }
    let created = provider.run("gh", &args);

    if !created.ok {
        return Err(Refusal(format!(
            "github: creating the issue failed: {}",
            said(&created)
        )));
    }
    let url = created
        .stdout
        .trim()
        .rsplit('\n')
        .next()
        .unwrap_or_default();
    let number = url
        .rsplit_once("/issues/")
        .map(|(_, tail)| tail)
        .filter(|tail| is_digits(tail))
        .ok_or_else(|| {
            Refusal(format!(
                "github: gh created an issue but printed no issue URL: {}",
                created.stdout
            ))
        })?;

    if let Some(parent) = &item.parent {
        let parent = parent.strip_prefix('#').unwrap_or(parent);
        // sub-issue links take the issue's database id, not its number
        let database = provider.run(
            "gh",
            &["api", &format!("repos/{repo}/issues/{number}"), "-q", ".id"],
        );
        let link = if database.ok {
            provider.run(
                "gh",
                &[
                    "api",
                    "-X",
                    "POST",
                    &format!("repos/{repo}/issues/{parent}/sub_issues"),
                    "-F",
                    &format!("sub_issue_id={}", database.stdout),
                ],
            )
        } else {
            database
        };

        if !link.ok {
            return Err(Refusal(format!(
                "github: created {url} but could not attach it to #{parent}: {}",
                said(&link)
            )));
        }
    }

    Ok(WorkItem {
        id: number.to_owned(),
        title: item.title.clone(),
        url: url.to_owned(),
    })
}

pub(crate) fn edit(provider: &Provider<'_>, id: &str, edit: &Edit) -> Result<(), Refusal> {
    let number = provider.normalize(id);
    let repo = issues::repo(provider)?;
    let lists = [
        ("--add-label", &edit.add_labels),
        ("--remove-label", &edit.remove_labels),
        ("--add-assignee", &edit.add_assignees),
        ("--remove-assignee", &edit.remove_assignees),
    ];
    let args: Vec<&str> = ["issue", "edit", &number, "-R", &repo]
        .into_iter()
        .chain(edit.title.iter().flat_map(|title| ["--title", title]))
        .chain(edit.body.iter().flat_map(|body| ["--body", body]))
        .chain(
            lists
                .iter()
                .flat_map(|(flag, names)| names.iter().flat_map(|name| [*flag, name])),
        )
        .collect();

    provider.wrote("gh", &args, &format!("github: updating #{number} failed"))
}

const fn fill_new(_provider: &Provider<'_>, _id: &str) -> Vec<String> {
    Vec::new()
}

fn write_estimate(_provider: &Provider<'_>, _id: &str, _value: &str) -> Result<String, Refusal> {
    Err(Refusal(
        "project-management.sync.estimate-field is not set for jira".to_owned(),
    ))
}

fn stale(provider: &Provider<'_>, ids: &[&str]) -> Option<String> {
    let repo = issues::repo(provider).ok()?;
    let numbers: Vec<&str> = ids.iter().copied().filter_map(issues::number).collect();

    (!numbers.is_empty())
        .then(|| format!("/gh/invalidate?repo={repo}&numbers={}", numbers.join(",")))
}

/// The issue number in `id`, for a `gh` argument: anything but digits could be read as a flag or another issue.
fn number_of(id: &str) -> Result<String, Refusal> {
    issues::number(id)
        .map(str::to_owned)
        .ok_or_else(|| Refusal(format!("github: '{id}' is not an issue number")))
}

fn is_done(provider: &Provider<'_>, id: &str) -> Result<bool, Refusal> {
    let repo = issues::repo(provider)?;
    let ran = provider.run(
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

/// The number at the end of an issue API URL of `repo`, none for another repo's or a malformed URL.
fn own_issue_number(url: &str, repo: &str) -> Option<String> {
    let (owner_repo, number) = issue_api_target(url)?;

    (ob_config::is_owner_repo(&owner_repo) && owner_repo.to_lowercase() == repo.to_lowercase())
        .then_some(number)
}

fn parent_of(provider: &Provider<'_>, id: &str) -> Result<Option<String>, Refusal> {
    let number = number_of(id)?;
    let repo = issues::repo(provider)?;
    let ran = provider.run("gh", &["api", &format!("repos/{repo}/issues/{number}")]);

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

fn close(provider: &Provider<'_>, id: &str) -> Result<(), Refusal> {
    let number = number_of(id)?;
    let repo = issues::repo(provider)?;

    provider.wrote(
        "gh",
        &["issue", "close", &number, "-R", &repo],
        &format!("github: closing #{number} failed"),
    )
}

fn add_comment(provider: &Provider<'_>, id: &str, text: &str) -> Result<(), Refusal> {
    let number = number_of(id)?;
    let repo = issues::repo(provider)?;

    provider.wrote(
        "gh",
        &["issue", "comment", &number, "-R", &repo, "--body", text],
        &format!("github: commenting on #{number} failed"),
    )
}

fn reopen(provider: &Provider<'_>, id: &str, _status: Option<&str>) -> Result<(), Refusal> {
    let number = number_of(id)?;
    let repo = issues::repo(provider)?;

    provider.wrote(
        "gh",
        &["issue", "reopen", &number, "-R", &repo],
        &format!("github: reopening #{number} failed"),
    )
}

fn comment_item(provider: &Provider<'_>, id: &str, text: &str) -> Result<bool, Refusal> {
    let number = number_of(id)?;
    let repo = issues::repo(provider)?;

    provider.comment_once(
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
        &["issue", "comment", &number, "-R", &repo, "--body", text],
        text,
        &format!("github: commenting on #{number} failed"),
    )
}

fn find_by_body(provider: &Provider<'_>, phrase: &str) -> Result<Option<WorkItem>, Refusal> {
    let repo = issues::repo(provider)?;
    let ran = provider.run(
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
        return Err(Refusal(format!(
            "github: searching for '{phrase}' failed: {}",
            said(&ran)
        )));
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

fn string_at(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}
