//! `overbridge item view|from-branch|branch|assigned|create|edit|close|comment|reopen`: read a work item from the repo's
//! `project-management` tracker via [`pm::Cli`] (`gh` or `jira`).
//!
//! Every failure is `overbridge: <message>`, exit 1. Flags follow Node's strict `parseArgs` over all of
//! `item`'s options, so another action's flag (such as `--done`) is accepted and ignored.

mod brief;
mod brief_run;
mod close;
mod pm;
mod start_names;
#[cfg(test)]
mod tests;
mod tracker;
#[cfg(test)]
mod write_tests;

use std::io::Read as _;
use std::path::PathBuf;

use ob_env::Env;
use ob_forge::{Forge, GhRequest, Need};
use ob_git::worktree::Git;
use serde_json::Value;

pub use brief::{Claim, Facts};
pub use pm::{
    Cli, Edit, FillTicket, ItemProvider, ItemProviders, MAX_ANCESTORS, NewItem, Proc, Provider,
    Ran, Settings, StatusWrite, SyncProvider, SyncProviders, SyncTarget, WorkItem, elements,
    first_text, named, said,
};

/// A work item `item create` just filed, from the repo folder `dir`.
#[derive(Debug, Clone, Copy)]
pub struct Filed<'run> {
    pub dir: &'run std::path::Path,
    pub id: &'run str,
    pub title: &'run str,
    pub parent: Option<&'run str>,
}

/// Told each filed item; what it answers is printed with the item. `ob` supplies the real one
/// (`ob-life`, a layer above).
pub type OnFiled<'run> = dyn Fn(&Filed<'_>) -> Option<String> + 'run;

/// How long one git call may run before it is killed and read as failed.
const GIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

pub use start_names::{ItemFacts, ItemNames, NameFault, branch_stamp};
pub use tracker::{Written as TrackerWrite, sync_tracker};

use ob_cmd::{Exit, Io, Server};

/// Why an `item` command stopped, as the message after `overbridge: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub String);

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self(message)
    }
}

/// The `item` options that take a value.
const VALUE_OPTIONS: &[&str] = &[
    "title",
    "body",
    "body-file",
    "label",
    "parent",
    "gap",
    "gap-file",
    "add-label",
    "remove-label",
    "add-assignee",
    "remove-assignee",
    "status",
    "estimate",
];

/// The `item` options that are bare flags.
const FLAG_OPTIONS: &[&str] = &["tech-debt", "done", "partial"];

/// What the flags of an `item` action came to.
#[derive(Debug, Default, PartialEq, Eq)]
struct Parsed {
    title: Option<String>,
    body: Option<String>,
    body_file: Option<String>,
    labels: Vec<String>,
    parent: Option<String>,
    tech_debt: bool,
    fresh: bool,
    closing: close::Closing,
    gap: Option<String>,
    gap_file: Option<String>,
    add_labels: Vec<String>,
    remove_labels: Vec<String>,
    add_assignees: Vec<String>,
    remove_assignees: Vec<String>,
    status: Option<String>,
    estimate: Option<String>,
    positionals: Vec<String>,
}

/// Whether `value` reads as another option, so a value-taking option before it is missing its value.
fn option_like(value: &str) -> bool {
    value.len() > 1 && value.starts_with('-')
}

/// `args` as Node's strict `parseArgs` reads them, or its error text.
fn parse(args: &[&str], values: &[&str], flags: &[&str]) -> Result<Parsed, Refusal> {
    let mut parsed = Parsed::default();
    let mut rest = args.iter().copied();

    while let Some(arg) = rest.next() {
        if arg == "--" {
            parsed.positionals.extend(rest.by_ref().map(str::to_owned));

            break;
        }
        let Some(long) = arg.strip_prefix("--") else {
            if option_like(arg) {
                let short: String = arg.chars().take(2).collect();

                return Err(Refusal(unknown(&short)));
            }
            parsed.positionals.push(arg.to_owned());

            continue;
        };
        let (name, inline) = match long.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (long, None),
        };

        if flags.contains(&name) {
            match name {
                "fresh" => parsed.fresh = true,
                "tech-debt" => parsed.tech_debt = true,
                "done" => parsed.closing = parsed.closing.with_done(),
                "partial" => parsed.closing = parsed.closing.with_partial(),
                _ => {}
            }

            if inline.is_some() {
                return Err(Refusal(format!(
                    "Option '--{name}' does not take an argument"
                )));
            }
        } else if values.contains(&name) {
            let value = match inline {
                Some(value) => value.to_owned(),
                None => match rest.next() {
                    None => {
                        return Err(Refusal(format!(
                            "Option '--{name} <value>' argument missing"
                        )));
                    }
                    Some(next)
                        if option_like(next)
                            && !(matches!(name, "body" | "title")
                                && next.contains(char::is_whitespace)) =>
                    {
                        return Err(Refusal(format!(
                            "Option '--{name}' argument is ambiguous.\nDid you forget to specify the option argument for '--{name}'?\nTo specify an option argument starting with a dash use '--{name}=-XYZ'."
                        )));
                    }
                    Some(next) => next.to_owned(),
                },
            };

            match name {
                "title" => parsed.title = Some(value),
                "body" => parsed.body = Some(value),
                "body-file" => parsed.body_file = Some(value),
                "label" => parsed.labels.extend(listed(&value)),
                "add-label" => parsed.add_labels.extend(listed(&value)),
                "remove-label" => parsed.remove_labels.extend(listed(&value)),
                "add-assignee" => parsed.add_assignees.extend(listed(&value)),
                "remove-assignee" => parsed.remove_assignees.extend(listed(&value)),
                "status" => parsed.status = Some(value),
                "estimate" => parsed.estimate = Some(value),
                "parent" => parsed.parent = Some(value),
                "gap" => parsed.gap = Some(value),
                "gap-file" => parsed.gap_file = Some(value),
                _ => {}
            }
        } else {
            return Err(Refusal(unknown(&format!("--{name}"))));
        }
    }

    Ok(parsed)
}

/// The names of a comma-separated value.
fn listed(value: &str) -> impl Iterator<Item = String> + '_ {
    value
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

fn unknown(option: &str) -> String {
    format!(
        "Unknown option '{option}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{option}\""
    )
}

/// A failure: `overbridge: <message>` on stderr and exit 1.
fn refuse(io: &mut Io<'_>, message: &str) -> Exit {
    writeln!(io.err, "overbridge: {message}").unwrap_or_default();

    Exit::Code(1)
}

/// What an action reaches outside the provider for: the current branch, and the text of a file (`-` is stdin).
struct Reach<'reach> {
    current_branch: &'reach dyn Fn() -> String,
    read: &'reach Reader<'reach>,
}

/// The text of `file` through the reader (`-` is stdin).
fn body_text(reach: &Reach<'_>, file: &str) -> Result<String, Refusal> {
    (reach.read)(file)
}

/// The body a flag gives: `--body`, else the text of `--body-file`.
fn body_of(parsed: &Parsed, reach: &Reach<'_>) -> Result<String, Refusal> {
    match (&parsed.body, &parsed.body_file) {
        (Some(text), _) => Ok(text.clone()),
        (None, Some(file)) => (reach.read)(file),
        (None, None) => Err(Refusal(
            "pass --body or --body-file (use - for stdin)".to_owned(),
        )),
    }
}

/// What an action prints, or the message that says why it failed.
fn act(
    action: &str,
    provider: &Provider<'_>,
    pm: &Value,
    parsed: &Parsed,
    reach: &Reach<'_>,
) -> Result<String, Refusal> {
    let id = parsed.positionals.first().map(String::as_str);
    let require_id =
        || id.ok_or_else(|| format!("overbridge item {action}: an item id is required"));

    match action {
        "view" => {
            let id = require_id()?;
            let title = provider
                .title(id)?
                .ok_or_else(|| format!("{id}: not found"))?;

            Ok(
                serde_json::json!({"id": id, "title": title, "url": provider.link(id)?})
                    .to_string(),
            )
        }
        // a branch that names no item is an answer, not an error: print null and exit 0
        "from-branch" => {
            let branch = id.map_or_else(reach.current_branch, str::to_owned);
            let found = ob_config::item_id_of(Some(pm), Some(&branch));

            Ok(if found.is_empty() {
                "null".to_owned()
            } else {
                found
            })
        }
        "branch" => {
            let id = require_id()?;
            let title = match &parsed.title {
                Some(given) => given.clone(),
                None => provider
                    .title(id)?
                    .ok_or_else(|| format!("{id}: not found; pass --title"))?,
            };

            provider.branch_name(id, &title)
        }
        "create" => {
            let title = parsed
                .title
                .as_deref()
                .filter(|text| !text.is_empty())
                .ok_or_else(|| Refusal("overbridge item create: --title is required".to_owned()))?;
            let item = NewItem {
                title: title.to_owned(),
                body: body_of(parsed, reach)?,
                labels: parsed.labels.clone(),
                parent: parsed.parent.clone().filter(|text| !text.is_empty()),
            };
            file_item(provider, &item, parsed.tech_debt)
        }
        "edit" => {
            let id = require_id()?;
            let body = match (&parsed.body, &parsed.body_file) {
                (None, None) => None,
                _ => Some(body_of(parsed, reach)?),
            };
            let edit = Edit {
                title: parsed.title.clone(),
                body,
                add_labels: parsed.add_labels.clone(),
                remove_labels: parsed.remove_labels.clone(),
                add_assignees: parsed.add_assignees.clone(),
                remove_assignees: parsed.remove_assignees.clone(),
            };
            apply_edit(provider, id, &edit, parsed.estimate.as_deref())
        }
        "comment" => {
            let id = require_id()?;

            provider.add_comment(id, &body_of(parsed, reach)?)?;

            Ok(String::new())
        }
        "reopen" => {
            let id = require_id()?;

            provider.reopen_item(id, parsed.status.as_deref())?;

            Ok(String::new())
        }
        _ => {
            Ok(Value::Array(provider.assigned()?.iter().map(WorkItem::json).collect()).to_string())
        }
    }
}

/// File `item` and print it, with what Jira left unset on it.
fn file_item(provider: &Provider<'_>, item: &NewItem, tech_debt: bool) -> Result<String, Refusal> {
    let made = if tech_debt {
        provider.create_tech_debt_item(item)?
    } else {
        provider.create_item(item)?
    };
    let skipped = provider.fill_new(&made.id);
    let mut printed = made.json();

    if let Some(fields) = printed.as_object_mut() {
        fields.insert("note".to_owned(), Value::String(filed_note(&made.id)));

        if !skipped.is_empty() {
            fields.insert("skipped".to_owned(), skipped.into());
        }
    }

    Ok(printed.to_string())
}

/// Make `edit` and write `estimate`; prints what became of the estimate.
fn apply_edit(
    provider: &Provider<'_>,
    id: &str,
    edit: &Edit,
    estimate: Option<&str>,
) -> Result<String, Refusal> {
    if *edit == Edit::default() && estimate.is_none() {
        return Err(Refusal(
            "overbridge item edit: pass --title, --body, --body-file, --add-label, --remove-label, --add-assignee, --remove-assignee or --estimate"
                .to_owned(),
        ));
    }

    if *edit != Edit::default() {
        provider.edit_item(id, edit)?;
    }

    estimate.map_or_else(
        || Ok(String::new()),
        |value| provider.write_estimate(id, value),
    )
}

/// What `item create` tells the agent: only it knows whether filing was the whole task, so code never marks.
fn filed_note(id: &str) -> String {
    format!(
        "If filing was your whole task, run cleanup_mark once every ticket you were asked for is filed (reason \"ticket filed\", items every id you filed, this one is {id}). Not if you were asked for anything else, or changes are uncommitted or unpushed, a task is open or a question waits on the user."
    )
}

/// The filed item `made` as printed, with what `on_filed` says of it under `armada`.
fn told(
    mut made: Value,
    dir: &std::path::Path,
    parsed: &Parsed,
    on_filed: Option<&OnFiled<'_>>,
) -> String {
    let said = on_filed
        .zip(made.get("id").and_then(Value::as_str))
        .and_then(|(on_filed, id)| {
            on_filed(&Filed {
                dir,
                id,
                title: parsed.title.as_deref().unwrap_or_default(),
                parent: parsed.parent.as_deref().filter(|text| !text.is_empty()),
            })
        });

    if let (Some(said), Some(fields)) = (said, made.as_object_mut()) {
        fields.insert("armada".to_owned(), Value::String(said));
    }

    made.to_string()
}

/// The repo holding the items: the tracker project when it is `owner/repo`, else the folder's.
fn tracker_repo(project: Option<&str>, local: impl FnOnce() -> Option<String>) -> Option<String> {
    project
        .filter(|name| ob_config::is_owner_repo(name))
        .map(str::to_owned)
        .or_else(local)
}

/// Issue `number` with its body and comments, through the server's cache.
pub fn read_issue(
    env: &Env,
    (server, forge): (&dyn Server, Forge),
    dir: &std::path::Path,
    project: Option<&str>,
    number: u64,
) -> Option<ob_forge::ForgeItem> {
    let request = GhRequest::Items {
        repo: tracker_repo(project, || ob_cmd::slug_of_dir(dir))?,
        numbers: vec![number],
        need: Need::Meta,
        fresh: false,
        body: true,
        links: true,
        heads: std::collections::BTreeMap::new(),
    };
    let world = brief_run::World {
        dir,
        env,
        server,
        forge,
    };

    Facts::ask(&world, &request)
        .ok()?
        .items?
        .remove(&number)?
        .item
}

/// Reads the text of a file, or of stdin for `-`.
pub type Reader<'read> = dyn Fn(&str) -> Result<String, Refusal> + 'read;

/// What a run reads through, in place of the real programs: `gh` and `jira`, and the brief's facts.
#[derive(Clone, Copy)]
pub struct Seams<'run> {
    pub(crate) cli: Option<&'run dyn Cli>,
    pub(crate) facts: Option<&'run dyn Facts>,
    /// The text of a file, or of stdin for `-`, in place of the real ones.
    pub(crate) read: Option<&'run Reader<'run>>,
    pub(crate) server: &'run dyn Server,
    pub(crate) forge: Forge,
    pub(crate) on_filed: Option<&'run OnFiled<'run>>,
    pub(crate) items: ItemProviders,
}

impl std::fmt::Debug for Seams<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Seams").finish_non_exhaustive()
    }
}

impl<'run> Seams<'run> {
    /// The real programs and the linked trackers, asking `server` what a read needs from it.
    pub const fn real(server: &'run dyn Server, items: ItemProviders, forge: Forge) -> Self {
        Self {
            items,
            cli: None,
            facts: None,
            read: None,
            server,
            forge,
            on_filed: None,
        }
    }

    /// These seams, running `cli` for the tracker's programs.
    #[must_use]
    pub const fn over(mut self, cli: &'run dyn Cli) -> Self {
        self.cli = Some(cli);
        self
    }

    /// These seams, reading a brief's facts from `facts`.
    #[must_use]
    pub const fn knowing(mut self, facts: &'run dyn Facts) -> Self {
        self.facts = Some(facts);
        self
    }

    /// These seams, reading a body file through `read`.
    #[must_use]
    pub const fn reading(mut self, read: &'run Reader<'run>) -> Self {
        self.read = Some(read);
        self
    }

    /// These seams, telling `on_filed` of an item `item create` files.
    #[must_use]
    pub const fn filing(mut self, on_filed: &'run OnFiled<'run>) -> Self {
        self.on_filed = Some(on_filed);
        self
    }
}

/// The text of `file` (relative to `cwd`), or of stdin for `-`.
fn read_text(cwd: &std::path::Path, file: &str) -> Result<String, Refusal> {
    let read = if file == "-" {
        let mut text = String::new();

        std::io::stdin().read_to_string(&mut text).map(|_| text)
    } else {
        std::fs::read_to_string(cwd.join(file))
    };

    read.map_err(|why| Refusal(format!("{file}: {why}")))
}

/// The repo folder and its resolved config, or the refusal.
fn config_of(env: &Env, git: &dyn Git, io: &mut Io<'_>) -> Result<(PathBuf, Value), Exit> {
    let dir = git.toplevel(&env.cwd).unwrap_or_else(|| env.cwd.clone());
    let dir_text = dir.to_string_lossy().into_owned();

    ob_config_run::config_get::resolve(env, git, Some(&dir_text))
        .map(|config| (dir, config))
        .ok_or_else(|| refuse(io, &format!("cannot read the config of {dir_text}")))
}

/// `item brief <id> [--fresh]`.
fn brief(env: &Env, git: &dyn Git, seams: Seams<'_>, rest: &[&str], io: &mut Io<'_>) -> Exit {
    let parsed = match parse(rest, &[], &["fresh"]) {
        Ok(parsed) => parsed,
        Err(message) => return refuse(io, &message.0),
    };
    let [id] = parsed.positionals.as_slice() else {
        return refuse(io, brief_run::USAGE);
    };
    let (dir, config) = match config_of(env, git, io) {
        Ok(found) => found,
        Err(exit) => return exit,
    };
    let proc = Proc(&dir);
    let world = brief_run::World {
        dir: &dir,
        env,
        server: seams.server,
        forge: seams.forge,
    };

    brief_run::run(
        brief_run::Setup {
            dir: &dir,
            config: &config,
            items: seams.items,
            cli: seams.cli.unwrap_or(&proc),
            facts: seams.facts.unwrap_or(&world),
            forge: seams.forge,
            own: env.name.clone(),
            repo: dir
                .strip_prefix(&env.root)
                .ok()
                .filter(|inside| inside.components().count() == 2)
                .and_then(std::path::Path::file_name)
                .map(|name| name.to_string_lossy().into_owned()),
        },
        (id, parsed.fresh),
        io,
    )
}

/// `item <action> ...` for `view`, `from-branch`, `branch`, `assigned` and `brief`; `args` start at the action.
pub fn run(env: &Env, git: &dyn Git, seams: Seams<'_>, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some((action, rest)) = args.split_first() else {
        return refuse(io, "usage: overbridge item <action>");
    };

    if *action == "brief" {
        return brief(env, git, seams, rest, io);
    }
    if (*action == "comment" || *action == "close" && rest.contains(&"--partial"))
        && let Some(why) = ob_cmd::comment_refusal(env, ob_proc::under_agent())
    {
        return refuse(io, why);
    }
    let (dir, config) = match config_of(env, git, io) {
        Ok(found) => found,
        Err(exit) => return exit,
    };
    let dir_text = dir.to_string_lossy().into_owned();
    let block = config.get("projectManagement");
    let Some((block, settings)) =
        block.and_then(|found| Some((found, Settings::from_json(found)?)))
    else {
        return refuse(
            io,
            &format!(
                "{dir_text}: no project-management in overbridge.yml (see 'overbridge config show')"
            ),
        );
    };
    let proc = Proc(&dir);
    let provider = match Provider::new(settings, seams.cli.unwrap_or(&proc), seams.items) {
        Ok(provider) => provider,
        Err(message) => return refuse(io, &message.0),
    };
    let parsed = match parse(rest, VALUE_OPTIONS, FLAG_OPTIONS) {
        Ok(parsed) => parsed,
        Err(message) => return refuse(io, &message.0),
    };
    let current =
        || ob_git::git_text(&dir, &["branch", "--show-current"], GIT_LIMIT).unwrap_or_default();
    let real = |file: &str| read_text(&env.cwd, file);
    let reach = Reach {
        current_branch: &current,
        read: seams.read.unwrap_or(&real),
    };

    // a write that failed part-way may still have changed something, so each one invalidates
    let written = |created: Option<&str>| {
        let named = [
            parsed.positionals.first().map(String::as_str),
            parsed.parent.as_deref(),
            created,
        ];
        forget(&provider, seams.server, named.into_iter().flatten());
    };

    if *action == "close" {
        let exit = close::run(&provider, &parsed, &reach, io);
        written(None);
        return exit;
    }

    let mut answered = act(action, &provider, block, &parsed, &reach);
    if ["create", "edit", "comment", "reopen"].contains(action) {
        let made = answered
            .as_ref()
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(text).ok());
        written(made.as_ref().and_then(|item| item.get("id")?.as_str()));
        if *action == "create"
            && let Some(made) = made
        {
            answered = Ok(told(made, &dir, &parsed, seams.on_filed));
        }
    }

    match answered {
        Ok(text) if text.is_empty() => Exit::Code(0),
        Ok(text) => match writeln!(io.out, "{text}") {
            Ok(()) => Exit::Code(0),
            Err(_) => Exit::Code(1),
        },
        Err(message) => refuse(io, &message.0),
    }
}

/// Tell the server's cache that `ids` changed.
fn forget<'ids>(
    provider: &Provider<'_>,
    server: &dyn Server,
    ids: impl Iterator<Item = &'ids str>,
) {
    let ids: Vec<&str> = ids.collect();

    // no server means no cache to drop
    if let Some(path) = provider.stale(&ids) {
        server.post(&path, "");
    }
}
