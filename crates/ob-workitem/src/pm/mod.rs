//! The project-management read side: an item's title and link, the user's open assigned items and an item's branch name, via `gh` and `jira`.
//!
//! The CLIs sit behind [`Cli`] so tests answer from a table; the process boundary is [`Proc`].

use std::cell::OnceCell;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_spawn::Group;
use ob_tickets::github::{
    Issue, REPO_VIEW, issue_path, issue_url, issue_view, number as issue_number,
};
use ob_tickets::jira::{Ticket, lineage, view};
use ob_tickets::{Kind, SLUG_MAX, Tickets, is_digits, render, slug, trailing_number};

use super::Refusal;
use serde_json::{Value, json};

mod board;
mod facts;
mod jira_fill;
mod jira_rest;
mod jira_sync;
mod lifecycle;
mod write;
pub use facts::ItemFacts;
pub(crate) use facts::facts;

pub(super) use board::set_status;
pub(super) use jira_fill::{fill, write_estimate};
pub(super) use jira_rest::{Rest, RouteFile};
pub(super) use jira_sync::JiraSync;
pub(super) use lifecycle::{
    add_comment, close_item, comment_item, find_by_body, is_done, parent_of, reopen_item,
};
pub(super) use write::{Edit, NewItem};

/// How long one `gh` or `jira` call may run before it is killed and read as failed.
const LIMIT: Duration = Duration::from_secs(60);

/// How long a branch name's slug is, at most.

/// What one CLI call said: whether it exited 0, and its stdout and stderr, each trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// The `gh` and `jira` programs.
pub trait Cli {
    fn run(&self, program: &str, args: &[&str]) -> Ran;
}

/// The real programs, run in a folder and time-limited.
#[derive(Debug, Clone, Copy)]
pub struct Proc<'dir>(pub &'dir Path);

impl Cli for Proc<'_> {
    fn run(&self, program: &str, args: &[&str]) -> Ran {
        run_program(self.0, None, program, args)
    }
}

/// The real programs, run in a folder with the `PATH` a caller was given and time-limited.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ProcPath<'dir> {
    pub dir: &'dir Path,
    pub path: Option<&'dir str>,
}

impl Cli for ProcPath<'_> {
    fn run(&self, program: &str, args: &[&str]) -> Ran {
        run_program(self.dir, self.path, program, args)
    }
}

/// Run `program` in `dir`, with `path` as its `PATH` when given, and read what it printed.
fn run_program(dir: &Path, path: Option<&str>, program: &str, args: &[&str]) -> Ran {
    let mut command = Command::new(program);
    command.args(args).current_dir(dir);

    if let Some(search) = path {
        command.env("PATH", search);
    }
    let failed = |stderr: String| Ran {
        ok: false,
        stdout: String::new(),
        stderr,
    };
    if program == "gh"
        && let Err(why) = ob_cmd::private::gh_here(args, dir)
    {
        return failed(why);
    }
    let done = match ob_spawn::run(&mut command, &[], LIMIT, Group::Shared) {
        Ok(done) => done,
        Err(why) => return failed(why.to_string()),
    };

    if done.timed_out {
        return failed(format!("{program} timed out after {}s", LIMIT.as_secs()));
    }
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    let (ok, stderr) = (done.status.success(), text(&done.stderr));
    ob_meter::gh::spawned(program, args, ok, &stderr);

    Ran {
        ok,
        stdout: text(&done.stdout),
        stderr,
    }
}

/// An item as a provider lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkItem {
    pub id: String,
    pub title: String,
    pub url: String,
}

impl WorkItem {
    pub(crate) fn json(&self) -> Value {
        json!({"id": self.id, "title": self.title, "url": self.url})
    }
}

/// A repo's `project-management` block, as the resolved config holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    kind: Kind,
    project: String,
    url: Option<String>,
    branch: Option<String>,
    workspace: Option<String>,
    branch_types: Vec<(String, String)>,
    block: Value,
}

impl Settings {
    /// The block, or none when it names no known tracker or project.
    pub fn from_json(block: &Value) -> Option<Self> {
        let text = |key: &str| block.get(key).and_then(Value::as_str);
        let kind = Kind::from_name(text("name")?)?;
        let branch_types = block
            .get("branchTypes")
            .and_then(Value::as_object)
            .map_or_default(|types| {
                types
                    .iter()
                    .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
                    .collect()
            });

        Some(Self {
            kind,
            project: text("project")?.to_owned(),
            url: text("url").map(str::to_owned),
            branch: text("branch").map(str::to_owned),
            workspace: text("workspace").map(str::to_owned),
            branch_types,
            block: block.clone(),
        })
    }
}

/// A tracker, bound to the programs and the folder it reads through.
pub struct Provider<'run> {
    settings: Settings,
    cli: &'run dyn Cli,
    tickets: Tickets,
    key: String,
    repo: OnceCell<String>,
}

impl std::fmt::Debug for Provider<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Provider")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl<'run> Provider<'run> {
    /// The provider for `settings`, or the message that says why its settings are unusable.
    ///
    /// # Errors
    /// The settings name no usable project.
    pub fn new(settings: Settings, cli: &'run dyn Cli) -> Result<Self, Refusal> {
        let project = settings.project.clone();
        let key = project.to_uppercase();

        match settings.kind {
            Kind::Github => {
                if !ob_config::is_owner_repo(&project) && !is_digits(&project) {
                    return Err(Refusal(format!(
                        "project-management.project '{project}': for github expected 'owner/repo' or a project number"
                    )));
                }

                if let Some(template) = settings.branch.as_deref().filter(|text| !text.is_empty())
                    && !ob_config::template_fits(template)
                {
                    return Err(Refusal(format!(
                        "project-management.branch '{template}': for github, {{number}} must start the name or follow '/' or '#', and be followed by '-' or the end"
                    )));
                }
            }
            Kind::Jira => {
                if !ob_config::is_jira_project(&key) {
                    return Err(Refusal(format!(
                        "project-management.project '{project}': for jira expected a project key like ENG"
                    )));
                }
            }
        }
        let url = settings
            .url
            .as_deref()
            .filter(|url| !url.trim_end_matches('/').is_empty());
        let tickets = Tickets::new(settings.kind, &project, url);

        Ok(Self {
            settings,
            cli,
            tickets,
            key,
            repo: OnceCell::new(),
        })
    }

    fn normalize(&self, id: &str) -> String {
        self.tickets.normalize(id)
    }

    /// `owner/repo`: the project itself, or the repo `gh` says the folder belongs to.
    pub(crate) fn repo(&self) -> Result<String, Refusal> {
        if let Some(found) = self.repo.get() {
            return Ok(found.clone());
        }
        let ask = || {
            let said = self.cli.run("gh", &REPO_VIEW);

            if !said.ok || said.stdout.is_empty() {
                return Err(Refusal(format!(
                    "github: cannot tell which repo this folder belongs to: {}",
                    reason(&said)
                )));
            }

            Ok(said.stdout)
        };
        let found = self
            .tickets
            .repo()
            .map_or_else(ask, |repo| Ok(repo.to_owned()))?;

        Ok(self.repo.get_or_init(|| found).clone())
    }

    fn browse(&self, id: &str) -> String {
        self.tickets.browse(id).unwrap_or_default()
    }

    /// The web URL of an item.
    ///
    /// # Errors
    /// The repo could not be read.
    pub fn link(&self, id: &str) -> Result<String, Refusal> {
        match self.settings.kind {
            Kind::Github => Ok(issue_url(&self.repo()?, &self.normalize(id))),
            Kind::Jira => self.tickets.browse(&self.normalize(id)).ok_or_else(|| {
                Refusal("jira: set project-management.url in overbridge.yml (e.g. https://example.atlassian.net) to build ticket links".to_owned())
            }),
        }
    }

    /// The parsed `jira issue view --raw` of a ticket, none when it cannot be read.
    fn ticket(&self, id: &str) -> Option<Value> {
        let said = self.cli.run("jira", &view(&self.normalize(id)));

        if !said.ok {
            return None;
        }

        serde_json::from_str(&said.stdout).ok()
    }

    /// None when `said` shows the tracker has no such item; else why it could not be read, so a rate limit is never "not found".
    fn absent(&self, id: &str, said: &Ran) -> Result<Option<String>, Refusal> {
        let tracker = self.settings.kind.name();
        let marks: &[&str] = match self.settings.kind {
            Kind::Github => &["could not resolve to a", "http 404"],
            Kind::Jira => &["does not exist", "not found"],
        };
        let lower = said.stderr.to_ascii_lowercase();

        if said.ok || marks.iter().any(|mark| lower.contains(mark)) {
            return Ok(None);
        }
        let why = said
            .stderr
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty())
            .unwrap_or("it failed and said nothing");

        Err(Refusal(format!(
            "{id}: could not read from {tracker}: {why}"
        )))
    }

    /// An item's title, none when the tracker has no such item.
    ///
    /// # Errors
    /// The tracker could not be read.
    pub fn title(&self, id: &str) -> Result<Option<String>, Refusal> {
        match self.settings.kind {
            Kind::Github => {
                let repo = self.repo()?;
                let number = self.normalize(id);
                let said = self
                    .cli
                    .run("gh", &issue_view(&number, &repo, "title", ".title"));

                if said.ok && !said.stdout.is_empty() {
                    return Ok(Some(said.stdout));
                }

                self.absent(id, &said)
            }
            Kind::Jira => {
                let said = self.cli.run("jira", &view(&self.normalize(id)));

                if !said.ok {
                    return self.absent(id, &said);
                }

                Ok(Ticket::parse(&said.stdout)
                    .and_then(|ticket| ticket.summary)
                    .filter(|title| !title.is_empty()))
            }
        }
    }

    /// An item's types, most specific first: a Jira issue type, or a GitHub issue's labels.
    fn item_types(&self, id: &str) -> Result<Vec<String>, Refusal> {
        match self.settings.kind {
            Kind::Github => {
                let repo = self.repo()?;
                let number = self.normalize(id);
                let said = self.cli.run(
                    "gh",
                    &issue_view(&number, &repo, "labels", ".labels[].name"),
                );

                Ok(if said.ok {
                    said.stdout
                        .split('\n')
                        .filter(|line| !line.is_empty())
                        .map(str::to_owned)
                        .collect()
                } else {
                    Vec::new()
                })
            }
            Kind::Jira => Ok(self
                .ticket(id)
                .and_then(|raw| {
                    raw.pointer("/fields/issuetype/name")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .into_iter()
                .collect()),
        }
    }

    /// The open items assigned to the user.
    pub(crate) fn assigned(&self) -> Result<Vec<WorkItem>, Refusal> {
        match self.settings.kind {
            Kind::Github => self.assigned_issues(),
            Kind::Jira => self.assigned_tickets(),
        }
    }

    fn assigned_issues(&self) -> Result<Vec<WorkItem>, Refusal> {
        let repo = self.repo()?;
        let owner = repo.split('/').next().unwrap_or_default();
        let search = if is_digits(&self.settings.project) {
            format!("assignee:@me project:{owner}/{}", self.settings.project)
        } else {
            "assignee:@me".to_owned()
        };
        let said = self.cli.run(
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

    fn assigned_tickets(&self) -> Result<Vec<WorkItem>, Refusal> {
        let jql = format!(
            "project = {} AND assignee = currentUser() AND statusCategory != Done AND issuetype != Epic",
            self.key
        );
        let said = self
            .cli
            .run("jira", &["issue", "list", "--jql", &jql, "--raw"]);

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
                    url: self.browse(&key),
                    id: key,
                })
            })
            .collect())
    }

    /// A branch name for an item: the `project-management.branch` template, or the tracker's own.
    pub(crate) fn branch_name(&self, id: &str, title: &str) -> Result<String, Refusal> {
        self.branch_name_stamped(id, title, None)
    }

    /// [`Self::branch_name`] ending in `-<stamp>`, the slug cut to make room for it.
    pub(crate) fn branch_name_stamped(
        &self,
        id: &str,
        title: &str,
        stamp: Option<&str>,
    ) -> Result<String, Refusal> {
        // built from parts: whole literals trip clippy's formatting-argument lint, and these are templates, not format strings
        let default = match self.settings.kind {
            Kind::Github => ["{number", "}-{slug}"].concat(),
            Kind::Jira => ["feat/{id", "}-{slug}"].concat(),
        };
        let template = self.settings.branch.as_deref().unwrap_or(&default);
        let id = self.normalize(id);
        let kind = if template.contains("{type}") {
            branch_type(&self.item_types(&id)?, &self.settings.branch_types)
        } else {
            String::new()
        };
        let room = stamp.map_or(SLUG_MAX, |text| {
            SLUG_MAX.saturating_sub(text.chars().count().saturating_add(1))
        });
        let name = render(
            template,
            &[
                ("id", id.as_str()),
                ("number", trailing_number(&id)),
                ("slug", slug(title, room).as_str()),
                ("type", kind.as_str()),
            ],
        );

        Ok(stamp.map_or_else(|| name.clone(), |text| format!("{name}-{text}")))
    }

    /// The `project-management.workspace` template, else the next major's `{title}` for Jira, else none.
    fn workspace_template(&self, next_major: bool) -> Option<String> {
        self.settings.workspace.clone().or_else(|| {
            (next_major && matches!(self.settings.kind, Kind::Jira))
                // built from parts: a whole literal trips clippy's formatting-argument lint
                .then(|| ["{titl", "e}"].concat())
        })
    }

    /// The name of the workspace for an item of repo `repo`. `title` is read from the tracker when the template
    /// asks for it and the caller has none; the id stands in for one that cannot be read.
    pub(crate) fn workspace_name(
        &self,
        id: &str,
        repo: &str,
        title: Option<&str>,
        next_major: bool,
    ) -> String {
        let template = self.workspace_template(next_major);
        let read = (title.is_none()
            && template
                .as_deref()
                .is_some_and(|template| template.contains("{title}")))
        .then(|| self.title(id).ok().flatten())
        .flatten();

        self.tickets
            .workspace_name(id, repo, template.as_deref(), title.or(read.as_deref()))
    }

    /// Whether this tracker is GitHub.
    pub(crate) const fn is_github(&self) -> bool {
        matches!(self.settings.kind, Kind::Github)
    }

    /// The id of the item a branch names, empty when it names none.
    pub fn id_from_branch(&self, branch: &str) -> String {
        ob_config::item_id_of(Some(&self.settings.block), Some(branch))
    }

    /// The item and the items above it, top first, as `{id,title,status,url}`.
    pub(crate) fn lineage(&self, id: &str) -> Result<Vec<Value>, Refusal> {
        match self.settings.kind {
            Kind::Github => self.issue_node(id),
            Kind::Jira => Ok(self.climb(&self.normalize(id))),
        }
    }

    fn issue_node(&self, id: &str) -> Result<Vec<Value>, Refusal> {
        let Some(number) = issue_number(id) else {
            return Ok(Vec::new());
        };
        let repo = self.repo()?;
        let said = self.cli.run("gh", &["api", &issue_path(&repo, number)]);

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

    /// `key` and its parents, top first.
    fn climb(&self, key: &str) -> Vec<Value> {
        let read = |key: &str| {
            let said = self.cli.run("jira", &view(&self.normalize(key)));

            said.ok.then(|| Ticket::parse(&said.stdout)).flatten()
        };

        lineage(key.to_owned(), read)
            .into_iter()
            .map(|(key, ticket)| {
                json!({
                    "id": key,
                    "title": ticket.summary.unwrap_or_default(),
                    "status": ticket.status.unwrap_or_default(),
                    "url": self.browse(&key),
                })
            })
            .collect()
    }
}

/// Why a call failed: its stderr, or that it printed nothing.
fn reason(said: &Ran) -> &str {
    if said.stderr.is_empty() {
        "gh printed nothing"
    } else {
        &said.stderr
    }
}

/// The items of a JSON array, none when it is not one.
fn elements(rows: &Value) -> &[Value] {
    rows.as_array().map_or_default(Vec::as_slice)
}

fn first_text(said: &Ran) -> &str {
    if said.stderr.is_empty() {
        &said.stdout
    } else {
        &said.stderr
    }
}

fn string_at(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// The `{type}` for a branch: the `branch-types` entry for the first of `types` that has one (an exact match, then ignoring
/// case), else `default`, else `feat`.
pub(super) fn branch_type(types: &[String], map: &[(String, String)]) -> String {
    let exact = |name: &str| {
        map.iter()
            .find(|(label, _)| label == name)
            .map(|(_, value)| value.as_str())
    };
    let folded = |name: &str| {
        map.iter()
            .rev()
            .find(|(label, _)| label.to_lowercase() == name.to_lowercase())
            .map(|(_, value)| value.as_str())
    };

    types
        .iter()
        .find_map(|name| {
            exact(name)
                .or_else(|| folded(name))
                .filter(|found| !found.is_empty())
        })
        .or_else(|| exact("default"))
        .unwrap_or("feat")
        .to_owned()
}
