//! The project-management read side: an item's title and link, the user's open assigned items and an item's branch name, via `gh` and `jira`.
//!
//! The CLIs sit behind [`Cli`] so tests answer from a table; the process boundary is [`Proc`].

use std::cell::OnceCell;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_spawn::Group;
use ob_tickets::github::REPO_VIEW;
use ob_tickets::{Kind, Tickets, render, trailing_number};

use super::Refusal;
use serde_json::{Value, json};

mod board;
mod facts;
mod jira_fill;
mod jira_rest;
mod jira_sync;
mod port;
mod write;
pub use facts::{ItemFacts, MAX_ANCESTORS, named};
pub use port::{ItemProvider, ItemProviders};

pub use board::set_status;
pub use jira_fill::{fill, write_estimate};
pub use jira_rest::Rest;
pub(super) use jira_rest::RouteFile;
pub(super) use jira_sync::JiraSync;
pub use jira_sync::{JiraApi, Method};
pub use write::{Edit, NewItem, said};

/// How long one `gh` or `jira` call may run before it is killed and read as failed.
const LIMIT: Duration = Duration::from_secs(60);

/// How long a branch name's slug is, at most.
const SLUG_MAX: usize = 40;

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
pub struct WorkItem {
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

    #[must_use]
    pub fn project(&self) -> &str {
        &self.project
    }

    /// The branch template, when the block sets one.
    #[must_use]
    pub fn branch(&self) -> Option<&str> {
        self.branch.as_deref()
    }
}

/// A tracker, bound to the programs and the folder it reads through.
#[expect(
    clippy::multiple_inherent_impl,
    reason = "the shared reads, the port calls and the shared writes each keep their file"
)]
pub struct Provider<'run> {
    settings: Settings,
    cli: &'run dyn Cli,
    tickets: Tickets,
    key: String,
    repo: OnceCell<String>,
    port: ItemProvider,
}

impl std::fmt::Debug for Provider<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Provider")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl<'run> Provider<'run> {
    /// The provider for `settings`, served by the port of `ports` it names, or the message that says why it cannot be had.
    ///
    /// # Errors
    /// No linked provider serves the tracker, or the settings name no usable project.
    pub fn new(
        settings: Settings,
        cli: &'run dyn Cli,
        ports: ItemProviders,
    ) -> Result<Self, Refusal> {
        let name = settings.kind.name();
        let port = *ports.iter().find(|port| port.name == name).ok_or_else(|| {
            Refusal(format!(
                "project-management.name '{name}': no provider serves it"
            ))
        })?;
        (port.check)(&settings)?;
        let project = settings.project.clone();
        let key = project.to_uppercase();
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
            port,
        })
    }

    #[must_use]
    pub fn project(&self) -> &str {
        &self.settings.project
    }

    /// The project uppercased, as a ticket key starts.
    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The `project-management` block.
    #[must_use]
    pub const fn block(&self) -> &Value {
        &self.settings.block
    }

    #[must_use]
    pub const fn tickets(&self) -> &Tickets {
        &self.tickets
    }

    /// Run one of the tracker's programs.
    #[must_use]
    pub fn run(&self, program: &str, args: &[&str]) -> Ran {
        self.cli.run(program, args)
    }

    /// Comment with `add` unless a line of what `list` prints already says `text`; whether a comment was added.
    ///
    /// # Errors
    /// The add failed; `what` opens the message.
    #[expect(
        clippy::too_many_arguments,
        reason = "the program, its two command lines, the text and the failure words are each needed"
    )]
    pub fn comment_once(
        &self,
        program: &str,
        list: &[&str],
        add: &[&str],
        text: &str,
        what: &str,
    ) -> Result<bool, Refusal> {
        let listed = self.run(program, list);

        if listed.ok && has_comment_line(&listed.stdout, text) {
            return Ok(false);
        }

        self.wrote(program, add, what).map(|()| true)
    }

    #[must_use]
    pub fn normalize(&self, id: &str) -> String {
        self.tickets.normalize(id)
    }

    /// `owner/repo`: the project itself, or the repo `gh` says the folder belongs to.
    ///
    /// # Errors
    /// `gh` could not say.
    pub fn repo(&self) -> Result<String, Refusal> {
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

    /// The web URL of a ticket key, empty without a server URL.
    #[must_use]
    pub fn browse(&self, id: &str) -> String {
        self.tickets.browse(id).unwrap_or_default()
    }

    /// None when `said` shows the tracker has no such item; else why it could not be read, so a rate limit is never "not found".
    /// `marks` are the lowercase words the tracker's "no such item" holds.
    ///
    /// # Errors
    /// `said` failed for another reason.
    pub fn absent(&self, id: &str, said: &Ran, marks: &[&str]) -> Result<Option<String>, Refusal> {
        let tracker = self.port.name;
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
        let default = (self.port.default_branch)();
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
        self.tickets
            .workspace_name(id, repo, self.settings.workspace.as_deref())
    }

    /// The id of the item a branch names, empty when it names none.
    pub fn id_from_branch(&self, branch: &str) -> String {
        ob_config::item_id_of(Some(&self.settings.block), Some(branch))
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

/// Whether `listing` has a line equal to the single-line `text`.
fn has_comment_line(listing: &str, text: &str) -> bool {
    let wanted = text.trim();

    !wanted.contains('\n') && listing.lines().any(|line| line.trim() == wanted)
}

/// The items of a JSON array, none when it is not one.
#[must_use]
pub fn elements(rows: &Value) -> &[Value] {
    rows.as_array().map_or_default(Vec::as_slice)
}

/// What a failed command printed: stderr, else stdout.
#[must_use]
pub fn first_text(said: &Ran) -> &str {
    if said.stderr.is_empty() {
        &said.stdout
    } else {
        &said.stderr
    }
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
