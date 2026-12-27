//! The project-management read side: an item's title and link, the user's open assigned items and an item's branch name, via `gh` and `jira`.
//!
//! The CLIs sit behind [`Cli`] so tests answer from a table; the process boundary is [`Proc`].

use std::cell::OnceCell;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ob_spawn::wait_within;

use super::Refusal;
use serde_json::{Value, json};

mod board;
mod facts;
mod lifecycle;
mod write;
pub use facts::ItemFacts;
pub(crate) use facts::facts;

pub(super) use board::set_status;
pub(super) use lifecycle::{
    add_comment, close_item, comment_item, find_by_body, is_done, parent_of, reopen_item,
};
pub(super) use write::{Edit, NewItem};

/// How long one `gh` or `jira` call may run before it is killed and read as failed.
const LIMIT: Duration = Duration::from_secs(60);

/// How many levels a Jira lineage climbs at most.
const LINEAGE_MAX: usize = 5;

/// How long a branch name's slug is, at most.
const SLUG_MAX: usize = 40;

/// What one CLI call said: whether it exited 0, and its stdout and stderr, each trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ran {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// The `gh` and `jira` programs.
pub(crate) trait Cli {
    fn run(&self, program: &str, args: &[&str]) -> Ran;
}

/// The real programs, run in a folder and time-limited.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Proc<'dir>(pub &'dir Path);

fn drain<Stream: Read + Send + 'static>(stream: Option<Stream>) -> JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();

        if let Some(mut open) = stream {
            open.read_to_end(&mut bytes).unwrap_or_default();
        }

        bytes
    })
}

fn text(reader: JoinHandle<Vec<u8>>) -> String {
    let bytes = reader.join().unwrap_or_default();

    String::from_utf8_lossy(&bytes).trim().to_owned()
}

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
    command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(search) = path {
        command.env("PATH", search);
    }
    let spawned = command.spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(why) => {
            return Ran {
                ok: false,
                stdout: String::new(),
                stderr: why.to_string(),
            };
        }
    };
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let status = wait_within(&mut child, LIMIT);
    let (stdout, stderr) = (text(out), text(err));

    status.map_or_else(
        || Ran {
            ok: false,
            stdout: String::new(),
            stderr: format!("{program} timed out after {}s", LIMIT.as_secs()),
        },
        |done| {
            ob_meter::gh::spawned(program, args, done.success(), &stderr);
            Ran {
                ok: done.success(),
                stdout,
                stderr,
            }
        },
    )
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

/// Which tracker a repo uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Github,
    Jira,
}

/// A repo's `project-management` block, as the resolved config holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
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
    pub(crate) fn from_json(block: &Value) -> Option<Self> {
        let text = |key: &str| block.get(key).and_then(Value::as_str);
        let kind = match text("name")? {
            "github" => Kind::Github,
            "jira" => Kind::Jira,
            _ => return None,
        };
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

/// Whether `text` is a non-empty run of ASCII digits.
fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// A tracker, bound to the programs and the folder it reads through.
pub(crate) struct Provider<'run> {
    settings: Settings,
    cli: &'run dyn Cli,
    base: Option<String>,
    key: String,
    repo: OnceCell<String>,
}

impl<'run> Provider<'run> {
    /// The provider for `settings`, or the message that says why its settings are unusable.
    pub(crate) fn new(settings: Settings, cli: &'run dyn Cli) -> Result<Self, Refusal> {
        let project = settings.project.clone();
        let key = project.to_uppercase();

        match settings.kind {
            Kind::Github => {
                if !ob_ws::is_owner_repo(&project) && !is_digits(&project) {
                    return Err(Refusal(format!(
                        "project-management.project '{project}': for github expected 'owner/repo' or a project number"
                    )));
                }

                if let Some(template) = settings.branch.as_deref().filter(|text| !text.is_empty())
                    && !template_fits(template)
                {
                    return Err(Refusal(format!(
                        "project-management.branch '{template}': for github, {{number}} must start the name or follow '/' or '#', and be followed by '-' or the end"
                    )));
                }
            }
            Kind::Jira => {
                if !ob_ws::is_jira_project(&key) {
                    return Err(Refusal(format!(
                        "project-management.project '{project}': for jira expected a project key like ENG"
                    )));
                }
            }
        }
        let base = settings
            .url
            .as_deref()
            .map(|url| url.trim_end_matches('/').to_owned())
            .filter(|url| !url.is_empty());

        Ok(Self {
            settings,
            cli,
            base,
            key,
            repo: OnceCell::new(),
        })
    }

    /// `123` and `#123` become `123`, `123` and `eng-123` become `ENG-123`.
    fn normalize(&self, id: &str) -> String {
        match self.settings.kind {
            Kind::Github => id.strip_prefix('#').unwrap_or(id).to_owned(),
            Kind::Jira if is_digits(id) => format!("{}-{id}", self.key),
            Kind::Jira => id.to_uppercase(),
        }
    }

    /// `owner/repo`: the project itself, or the repo `gh` says the folder belongs to.
    pub(crate) fn repo(&self) -> Result<String, Refusal> {
        if let Some(found) = self.repo.get() {
            return Ok(found.clone());
        }
        let project = &self.settings.project;
        let found = if ob_ws::is_owner_repo(project) {
            project.clone()
        } else {
            let said = self.cli.run(
                "gh",
                &[
                    "repo",
                    "view",
                    "--json",
                    "nameWithOwner",
                    "-q",
                    ".nameWithOwner",
                ],
            );

            if !said.ok || said.stdout.is_empty() {
                return Err(Refusal(format!(
                    "github: cannot tell which repo this folder belongs to: {}",
                    reason(&said)
                )));
            }

            said.stdout
        };

        Ok(self.repo.get_or_init(|| found).clone())
    }

    fn browse(&self, id: &str) -> String {
        self.base
            .as_ref()
            .map_or_else(String::new, |base| format!("{base}/browse/{id}"))
    }

    /// The web URL of an item.
    pub(crate) fn link(&self, id: &str) -> Result<String, Refusal> {
        match self.settings.kind {
            Kind::Github => Ok(format!(
                "https://github.com/{}/issues/{}",
                self.repo()?,
                self.normalize(id)
            )),
            Kind::Jira => match self.base {
                Some(_) => Ok(self.browse(&self.normalize(id))),
                None => Err(Refusal("jira: set project-management.url in overbridge.yml (e.g. https://example.atlassian.net) to build ticket links".to_owned())),
            },
        }
    }

    /// The parsed `jira issue view --raw` of a ticket, none when it cannot be read.
    fn ticket(&self, id: &str) -> Option<Value> {
        let said = self
            .cli
            .run("jira", &["issue", "view", &self.normalize(id), "--raw"]);

        if !said.ok {
            return None;
        }

        serde_json::from_str(&said.stdout).ok()
    }

    /// None when `said` shows the tracker has no such item; else why it could not be read, so a rate limit is never "not found".
    fn absent(&self, id: &str, said: &Ran) -> Result<Option<String>, Refusal> {
        let (tracker, marks): (_, &[&str]) = match self.settings.kind {
            Kind::Github => ("github", &["could not resolve to a", "http 404"]),
            Kind::Jira => ("jira", &["does not exist", "not found"]),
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
    pub(crate) fn title(&self, id: &str) -> Result<Option<String>, Refusal> {
        match self.settings.kind {
            Kind::Github => {
                let repo = self.repo()?;
                let said = self.cli.run(
                    "gh",
                    &[
                        "issue",
                        "view",
                        &self.normalize(id),
                        "-R",
                        &repo,
                        "--json",
                        "title",
                        "-q",
                        ".title",
                    ],
                );

                if said.ok && !said.stdout.is_empty() {
                    return Ok(Some(said.stdout));
                }

                self.absent(id, &said)
            }
            Kind::Jira => {
                let said = self
                    .cli
                    .run("jira", &["issue", "view", &self.normalize(id), "--raw"]);

                if !said.ok {
                    return self.absent(id, &said);
                }

                Ok(serde_json::from_str::<Value>(&said.stdout)
                    .ok()
                    .and_then(|raw| {
                        raw.pointer("/fields/summary")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                    .filter(|title| !title.is_empty()))
            }
        }
    }

    /// An item's types, most specific first: a Jira issue type, or a GitHub issue's labels.
    fn item_types(&self, id: &str) -> Result<Vec<String>, Refusal> {
        match self.settings.kind {
            Kind::Github => {
                let repo = self.repo()?;
                let said = self.cli.run(
                    "gh",
                    &[
                        "issue",
                        "view",
                        &self.normalize(id),
                        "-R",
                        &repo,
                        "--json",
                        "labels",
                        "-q",
                        ".labels[].name",
                    ],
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

    /// The name of the workspace for an item of repo `repo`: the `project-management.workspace` template, or the tracker's own.
    pub(crate) fn workspace_name(&self, id: &str, repo: &str) -> String {
        let default = match self.settings.kind {
            Kind::Github => ["gh-{repo", "}-{number}"].concat(),
            Kind::Jira => ["{i", "d}"].concat(),
        };
        let template = self.settings.workspace.as_deref().unwrap_or(&default);
        let id = self.normalize(id);

        render(
            template,
            &[
                ("id", id.as_str()),
                ("number", trailing_number(&id)),
                ("repo", repo),
            ],
        )
    }

    /// Whether this tracker is GitHub.
    pub(crate) const fn is_github(&self) -> bool {
        matches!(self.settings.kind, Kind::Github)
    }

    /// The id of the item a branch names, empty when it names none.
    pub(crate) fn id_from_branch(&self, branch: &str) -> String {
        ob_ws::item_id_of(Some(&self.settings.block), Some(branch))
    }

    /// The item and the items above it, top first, as `{id,title,status,url}`.
    pub(crate) fn lineage(&self, id: &str) -> Result<Vec<Value>, Refusal> {
        match self.settings.kind {
            Kind::Github => self.issue_node(id),
            Kind::Jira => Ok(self.climb(&self.normalize(id), &[])),
        }
    }

    fn issue_node(&self, id: &str) -> Result<Vec<Value>, Refusal> {
        let number = id.strip_prefix('#').unwrap_or(id);

        if !is_digits(number) {
            return Ok(Vec::new());
        }
        let repo = self.repo()?;
        let said = self
            .cli
            .run("gh", &["api", &format!("repos/{repo}/issues/{number}")]);

        if !said.ok || said.stdout.is_empty() {
            return Ok(Vec::new());
        }
        let Ok(issue) = serde_json::from_str::<Value>(&said.stdout) else {
            return Ok(Vec::new());
        };
        let Some(title) = issue.get("title").and_then(Value::as_str) else {
            return Ok(Vec::new());
        };

        if issue.get("pull_request").is_some() {
            return Ok(Vec::new());
        }
        let status = issue
            .get("state")
            .and_then(Value::as_str)
            .map_or_else(String::new, str::to_lowercase);
        let url = issue.get("html_url").and_then(Value::as_str).map_or_else(
            || format!("https://github.com/{repo}/issues/{number}"),
            str::to_owned,
        );

        Ok(vec![
            json!({"id": number, "title": title, "status": status, "url": url}),
        ])
    }

    /// `key` and its parents, top first; stops at a ticket it cannot read, a loop or five levels.
    fn climb(&self, key: &str, seen: &[String]) -> Vec<Value> {
        if seen.len() >= LINEAGE_MAX || seen.iter().any(|held| held == key) {
            return Vec::new();
        }
        let Some(raw) = self.ticket(key) else {
            return Vec::new();
        };
        let text = |pointer: &str| {
            raw.pointer(pointer)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let node = json!({
            "id": key,
            "title": text("/fields/summary"),
            "status": text("/fields/status/name"),
            "url": self.browse(key),
        });
        let mut above = raw
            .pointer("/fields/parent/key")
            .and_then(Value::as_str)
            .filter(|parent| !parent.is_empty())
            .map_or_default(|parent| {
                let mut path = seen.to_vec();

                path.push(key.to_owned());

                self.climb(parent, &path)
            });

        above.push(node);

        above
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

/// Whether a GitHub branch template puts `{id}` or `{number}` first or after `/` or `#`, before `-` or the end.
pub(super) fn template_fits(template: &str) -> bool {
    ["{id}", "{number}"].iter().any(|holder| {
        template.match_indices(holder).any(|(at, _)| {
            let before = template.get(..at).unwrap_or_default();
            let after = template
                .get(at.saturating_add(holder.len())..)
                .unwrap_or_default();

            (before.is_empty() || before.ends_with(['/', '#']))
                && (after.is_empty() || after.starts_with('-'))
        })
    })
}

/// The digits that end `id` (before any trailing whitespace), else `id` itself.
pub(super) fn trailing_number(id: &str) -> &str {
    let trimmed = id.trim_end();
    let start = trimmed
        .rfind(|found: char| !found.is_ascii_digit())
        .map_or(0, |at| at.saturating_add(1));
    let digits = trimmed.get(start..).unwrap_or_default();

    if digits.is_empty() { id } else { digits }
}

/// Lowercase, hyphen-separated slug of `text`, at most `max` characters, never ending in a hyphen.
pub(super) fn slug(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut gap = false;

    for found in text.to_lowercase().chars() {
        if found.is_ascii_lowercase() || found.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.push(found);
        } else {
            gap = true;
        }
    }
    let mut cut: String = out.chars().take(max).collect();

    while cut.ends_with('-') {
        cut.pop();
    }

    cut
}

/// Fill `{name}` placeholders (lowercase letters only) from `vars`; a name with no value stays as written.
pub(super) fn render(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = template;

    while let Some(open) = rest.find('{') {
        out.push_str(rest.get(..open).unwrap_or_default());
        let tail = rest.get(open..).unwrap_or_default();
        let name = tail
            .get(1..)
            .and_then(|inner| inner.split_once('}'))
            .map(|(name, _)| name)
            .filter(|name| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_lowercase()));

        if let Some(known) = name {
            if let Some((_, value)) = vars.iter().find(|(label, _)| *label == known) {
                out.push_str(value);
            } else {
                out.push('{');
                out.push_str(known);
                out.push('}');
            }
            rest = tail
                .get(known.len().saturating_add(2)..)
                .unwrap_or_default();
        } else {
            out.push('{');
            rest = tail.get(1..).unwrap_or_default();
        }
    }
    out.push_str(rest);

    out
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
