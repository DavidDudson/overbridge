//! `overbridge review plan [--base ref] [--out dir] [--trigger t]`: everything `mob-review` works out before it
//! spawns a reviewer.
//!
//! Writes `files.txt`, `diff.patch`, `context.md`, a `<id>.jsonl` per comment reviewer and `plan.json` into the review folder and prints the plan
//! as one JSON line.
//!
//! Anything unreadable is `overbridge: <message>` and exit 1, decided before the folder is touched where
//! possible: another flag, a failed git or gh call, a panel naming no persona, an uncompilable glob, a
//! non-GitHub work-item provider, a non-review folder, a plan that would record itself in the history.

use ob_provider::Registry;
use ob_tickets::Kind;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use ob_env::Env;
use ob_gh::GhItem;
use regress::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

use super::context;
use super::panel::{self, Config, Enabled, Entry, PersonaFile, Skipped, Source};
use super::persona::{changed_files, frontmatter, whole};
use super::reviewers::{CommentReviewer, LocalReviewer, Reviewers};
use super::{fail, print, progress, usage};
use ob_cmd::git::{self, Out};
use ob_cmd::{Exit, Io};

/// Marks a folder this tool made, so a later plan knows its `*.json` are its own to clear.
const OUT_MARKER: &str = ".overbridge-review";

/// A diff that changes at least this many lines is worth a look at splitting into a stack.
const SPLIT_LINES: usize = 400;

/// A merge that leaves at most this share of the branch's changed lines means the base already holds the rest.
const CLEARLY_SMALLER_PERCENT: u64 = 80;

/// The harness runs at most this many subagents at once.
const HARNESS_SUBAGENT_CAP: u64 = 20;

/// A directory, the tracker project and an issue number, to that issue.
pub type ReadIssue<'run> = dyn Fn(&Path, Option<&str>, u64) -> Option<GhItem> + 'run;

/// A checkout to its disabled skills.
pub type Disabled<'run> = dyn Fn(&Path) -> Vec<(&'static str, &'static str)> + 'run;

/// What `review plan` asks its caller to read.
pub struct Reads<'run> {
    pub issue: &'run ReadIssue<'run>,
    pub disabled: &'run Disabled<'run>,
}

impl std::fmt::Debug for Reads<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reads").finish_non_exhaustive()
    }
}

/// What the plan reads from the machine, so a test can name it.
pub(super) struct Host<'run> {
    pub(super) providers: Registry,
    pub(super) reviewers: Reviewers,
    /// `gh <args>` in a directory.
    pub(super) gh: &'run dyn Fn(&Path, &[&str]) -> ob_gh::GhOut,
    /// The issue with that number in the tracker project or the directory's repo.
    pub(super) issue: &'run ReadIssue<'run>,
    /// The plugin skills a checkout turns off, each with the provider that is off.
    pub(super) disabled: &'run Disabled<'run>,
    /// The installed package: the folder holding `plugin-review/`.
    pub(super) package: Option<PathBuf>,
    pub(super) tmp: PathBuf,
    pub(super) home: PathBuf,
}

impl Host<'static> {
    fn from_env(providers: Registry, reviewers: Reviewers) -> Self {
        let named = |key: &str| {
            std::env::var_os(key)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let exe = std::env::current_exe().ok();
        let package = ob_env::package_dir(&|key| std::env::var(key).ok(), exe.as_deref());

        let package = package.filter(|found| found.join("plugin-review").join("skills").is_dir());

        Self {
            providers,
            reviewers,
            gh: &|dir, args| ob_gh::gh_run(Some(dir), args),
            issue: &|_, _, _| None,
            disabled: &|_| Vec::new(),
            package,
            tmp: named("TMPDIR").unwrap_or_else(|| PathBuf::from("/tmp")),
            home: named("HOME").unwrap_or_default(),
        }
    }
}

struct Ask<'a> {
    base: Option<&'a str>,
    out: Option<&'a str>,
    trigger: Option<&'a str>,
}

/// None for another flag, a flag with no value, a positional or an unknown trigger.
fn parse<'a>(args: &[&'a str]) -> Option<Ask<'a>> {
    let mut ask = Ask {
        base: None,
        out: None,
        trigger: None,
    };
    let mut rest = args.iter().copied();

    while let Some(arg) = rest.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(flag, value)| (flag, Some(value)));
        let slot = match flag {
            "--base" => &mut ask.base,
            "--out" => &mut ask.out,
            "--trigger" => &mut ask.trigger,
            _ => return None,
        };
        let value = inline.or_else(|| rest.next().filter(|text| !text.starts_with('-')))?;

        *slot = Some(value);
    }

    if ask
        .trigger
        .is_some_and(|found| !["ship-pr", "review-pr", "manual"].contains(&found))
    {
        return None;
    }

    Some(ask)
}

#[derive(Serialize)]
struct Scope {
    base: String,
    mode: &'static str,
    dir: String,
    files: usize,
    stat: String,
    branch: String,
    head: String,
    tree: String,
}

#[derive(Serialize)]
struct Size {
    lines: usize,
    split: bool,
}

#[derive(Serialize)]
struct Behind {
    count: u64,
    lines: u64,
    #[serde(rename = "afterMerge")]
    after_merge: u64,
    #[serde(rename = "mergeSmaller")]
    merge_smaller: bool,
    conflicts: bool,
}

/// A true or false the plan JSON holds.
#[derive(Serialize)]
#[serde(transparent)]
struct Flag(bool);

/// The plan, its fields in the order `plan.json` lists them.
#[derive(Serialize)]
struct Plan {
    empty: Flag,
    scope: Scope,
    size: Size,
    own: Flag,
    #[serde(rename = "alreadyReviewed")]
    already_reviewed: Flag,
    pr: Option<Value>,
    /// How many comments and review bodies each comment reviewer left, under its id.
    #[serde(flatten)]
    comments: Map<String, Value>,
    item: Option<String>,
    panel: &'static str,
    personas: Vec<Entry>,
    /// The root config's `agent-roles.reviewer`: the model and effort for the `default`-model personas; left out when unset.
    #[serde(rename = "reviewerRole", skip_serializing_if = "Option::is_none")]
    reviewer_role: Option<Value>,
    skipped: Vec<Skipped>,
    #[serde(rename = "codeReview")]
    code_review: Flag,
    /// Whether each local reviewer runs, under its id.
    #[serde(flatten)]
    local: Map<String, Value>,
    #[serde(rename = "startedAt")]
    started_at: u64,
    waves: Vec<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trigger: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    behind: Option<Behind>,
}

/// `git <args>` in `dir`.
fn git_in(dir: &Path, args: &[&str]) -> Out {
    git::run_out(dir, args)
}

/// Its stdout when it exits 0.
fn must(dir: &Path, args: &[&str]) -> Option<String> {
    let out = git_in(dir, args);

    out.ok.then_some(out.stdout)
}

fn count(text: &str) -> u64 {
    text.trim().parse().unwrap_or(0)
}

fn sum_numstat(text: &str) -> u64 {
    text.split('\n')
        .filter(|line| !line.is_empty())
        .map(|line| {
            let mut cells = line.split('\t');
            let (add, del) = (
                cells.next().unwrap_or_default(),
                cells.next().unwrap_or_default(),
            );

            // a binary file shows `-`: it has no line count
            count(add).saturating_add(count(del))
        })
        .sum()
}

/// `<number>` at the start of the branch or after `/` or `#`, then `-` or the end: the item GitHub names.
fn github_item(branch: &str) -> Option<String> {
    first_group(r"(?:^|[/#])(\d{1,7})(?:-|$)", branch)
}

fn waves(names: &[String], size: u64) -> Vec<Vec<String>> {
    if names.is_empty() {
        return Vec::new();
    }
    let step = if size >= 1 {
        usize::try_from(size).unwrap_or(usize::MAX)
    } else {
        names.len()
    };

    names.chunks(step).map(<[String]>::to_vec).collect()
}

fn reviewed_tree(meta: &Path, ws: &str, dir: &str) -> Option<String> {
    let text = std::fs::read_to_string(meta.join("review").join(format!("{ws}.json"))).ok()?;
    let parsed: Value = serde_json::from_str(&text).ok()?;

    parsed.get(dir)?.as_str().map(str::to_owned)
}

fn personas_in(entries: Vec<(String, PathBuf)>, source: Source) -> Vec<PersonaFile> {
    entries
        .into_iter()
        .filter_map(|(name, file)| {
            let text = std::fs::read_to_string(&file).ok()?;

            Some(PersonaFile {
                name,
                source,
                path: file.display().to_string(),
                front: frontmatter(&text),
            })
        })
        .collect()
}

fn sorted_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();

    names.sort();

    names
}

/// `<dir>/<name>/SKILL.md` or `<dir>/<name>.md`.
fn persona_at(dir: &Path, entry: &str) -> Option<(String, PathBuf)> {
    let (name, file) = entry.strip_suffix(".md").map_or_else(
        || (entry, dir.join(entry).join("SKILL.md")),
        |stem| (stem, dir.join(entry)),
    );

    file.exists().then(|| {
        (
            name.strip_prefix("persona-").unwrap_or(name).to_owned(),
            file,
        )
    })
}

fn built_in(package: &Path) -> Vec<(String, PathBuf)> {
    let dir = package.join("plugin-review").join("skills");

    sorted_entries(&dir)
        .into_iter()
        .filter_map(|entry| {
            let name = entry.strip_prefix("persona-")?.to_owned();
            let file = dir.join(&entry).join("SKILL.md");

            file.exists().then_some((name, file))
        })
        .collect()
}

fn expand(dir: &str, host: &Host<'_>, root: &Path) -> PathBuf {
    if dir == "~" {
        host.home.clone()
    } else if let Some(rest) = dir.strip_prefix("~/") {
        host.home.join(rest)
    } else if Path::new(dir).is_absolute() {
        PathBuf::from(dir)
    } else {
        root.join(dir)
    }
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    value?
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect()
}

/// A review folder that is new, empty or this tool's own. Its `*.json` are cleared. False for any other non-empty folder.
fn prepare(dir: &Path) -> bool {
    if dir.exists() {
        let entries = sorted_entries(dir);

        if entries.iter().any(|entry| entry == OUT_MARKER) {
            for entry in entries.iter().filter(|entry| {
                entry
                    .rsplit_once('.')
                    .is_some_and(|(_, extension)| extension == "json")
            }) {
                drop(std::fs::remove_file(dir.join(entry)));
            }
        } else if !entries.is_empty() {
            return false;
        }
    }

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .is_ok()
        && write_file(&dir.join(OUT_MARKER), "")
}

fn write_file(path: &Path, text: &str) -> bool {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .is_ok()
}

fn lines_text(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("{text}\n")
    }
}

/// What the plan took from GitHub: the PR of the branch.
fn read_pr(host: &Host<'_>, dir: &Path) -> Option<Value> {
    let out = (host.gh)(
        dir,
        &[
            "pr",
            "view",
            "--json",
            "number,url,title,baseRefName,isDraft,body",
        ],
    );

    if !out.ok || out.stdout.is_empty() {
        return None;
    }

    serde_json::from_str(&out.stdout).ok()
}

/// Every comment and review body of the PR by one comment reviewer, one JSON object per line.
fn comment_text(host: &Host<'_>, dir: &Path, number: u64, reviewer: &CommentReviewer) -> String {
    let login = reviewer.login;
    let inline = (host.gh)(
        dir,
        &[
            "api",
            "--paginate",
            &format!("repos/{{owner}}/{{repo}}/pulls/{number}/comments"),
            "--jq",
            &format!(
                ".[] | select(.user.login | test(\"{login}\"; \"i\")) | {{path, line: (.line // .original_line), body}}"
            ),
        ],
    );
    let bodies = (host.gh)(
        dir,
        &[
            "api",
            "--paginate",
            &format!("repos/{{owner}}/{{repo}}/pulls/{number}/reviews"),
            "--jq",
            &format!(
                ".[] | select(.user.login | test(\"{login}\"; \"i\")) | select(.body != \"\") | {{path: null, line: null, body}}"
            ),
        ],
    );

    [inline.stdout, bodies.stdout]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn behind(dir: &Path, base: &str, range: &[&str]) -> Option<Behind> {
    let count_behind =
        count(&must(dir, &["rev-list", "--count", &format!("HEAD..{base}")]).unwrap_or_default());

    if count_behind == 0 {
        return None;
    }
    let mut numstat = vec!["diff", "--numstat"];

    numstat.extend_from_slice(range);
    let lines = sum_numstat(&git_in(dir, &numstat).stdout);
    let merged = git_in(dir, &["merge-tree", "--write-tree", base, "HEAD"]);
    let tree = merged
        .stdout
        .split('\n')
        .next()
        .unwrap_or_default()
        .to_owned();
    let after_merge = if tree.is_empty() {
        lines
    } else {
        sum_numstat(&git_in(dir, &["diff", "--numstat", base, &tree]).stdout)
    };

    Some(Behind {
        count: count_behind,
        lines,
        after_merge,
        merge_smaller: after_merge.saturating_mul(100)
            <= lines.saturating_mul(CLEARLY_SMALLER_PERCENT),
        conflicts: !merged.ok,
    })
}

fn is_own(dir: &Path, base: &str) -> bool {
    let me = git_in(dir, &["config", "user.email"]).stdout;
    let merge_base = git_in(dir, &["merge-base", base, "HEAD"]).stdout;
    let log = git_in(
        dir,
        &["log", "--format=%ae", &format!("{merge_base}..HEAD")],
    )
    .stdout;
    let authors: Vec<&str> = log.split('\n').filter(|line| !line.is_empty()).collect();

    !me.is_empty() && !authors.is_empty() && authors.iter().all(|author| *author == me)
}

pub(super) fn run(
    env: &Env,
    (providers, reviewers): (Registry, Reviewers),
    args: &[&str],
    io: &mut Io<'_>,
    reads: &Reads<'_>,
) -> Exit {
    let host = Host {
        issue: reads.issue,
        disabled: reads.disabled,
        ..Host::from_env(providers, reviewers)
    };
    run_with(env, args, io, &host)
}

pub(super) fn run_with(env: &Env, args: &[&str], io: &mut Io<'_>, host: &Host<'_>) -> Exit {
    let Some(ask) = parse(args) else {
        return usage(io);
    };

    match plan(env, &ask, io, host) {
        Some(text) => {
            if let Some(why) = progress::damage(env) {
                drop(writeln!(
                    io.err,
                    "overbridge: the review's progress was not recorded: {why}"
                ));
            }

            print(io, &text)
        }
        None => fail(
            io,
            "could not plan the review. Run it in a repo worktree, on a branch with a diff. The config must load, and a named persona must exist",
        ),
    }
}

/// What `review` in the config says that the plan reads.
struct Settings {
    personas: Option<Vec<String>>,
    exclude: Vec<String>,
    local: Vec<(LocalReviewer, Enabled)>,
    record: bool,
    local_dir: String,
    max_parallel: Option<u64>,
}

/// The settings of the `review` block. None when it holds a value the command cannot read.
fn settings(review: &Value, local: &[LocalReviewer]) -> Option<Settings> {
    let personas = match review.get("personas") {
        None => None,
        Some(value) => Some(strings(Some(value))?),
    };
    let enabled = |id: &str| match review.get(id).and_then(|found| found.get("enabled")) {
        Some(Value::Bool(true)) => Enabled::Yes,
        Some(Value::Bool(false)) => Enabled::No,
        _ => Enabled::Auto,
    };

    Some(Settings {
        personas,
        exclude: strings(review.get("exclude"))?,
        local: local.iter().map(|one| (*one, enabled(one.id))).collect(),
        record: review
            .get("record")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        local_dir: review.get("localDir").and_then(Value::as_str)?.to_owned(),
        max_parallel: review.get("maxParallel").and_then(whole),
    })
}

pub(super) fn item_of(config: &Value, branch: &str, title: Option<&str>) -> Option<String> {
    let provider = config
        .get("projectManagement")
        .and_then(|found| found.get("name"))
        .and_then(Value::as_str)?;

    match Kind::from_name(provider)? {
        Kind::Github => github_item(branch).or_else(|| title.and_then(titled_item)),
        Kind::Jira => {
            let project = config
                .get("projectManagement")
                .and_then(|found| found.get("project"))
                .and_then(Value::as_str)
                .filter(|key| {
                    !key.is_empty() && key.chars().all(|found| found.is_ascii_alphanumeric())
                });
            let key = |text: &str| jira_key(text, project);

            key(branch).or_else(|| title.and_then(key))
        }
    }
}

fn pr_text<'a>(pr: Option<&'a Value>, key: &str) -> Option<&'a str> {
    pr.and_then(|found| found.get(key)).and_then(Value::as_str)
}

fn first_group(pattern: &str, text: &str) -> Option<String> {
    let found = Regex::new(pattern).ok()?.find(text)?;

    found
        .group(1)
        .and_then(|span| text.get(span))
        .map(str::to_owned)
}

fn titled_item(title: &str) -> Option<String> {
    first_group(r"#(\d{1,7})\b", title)
}

fn jira_key(text: &str, project: Option<&str>) -> Option<String> {
    let upper = project.map(str::to_ascii_uppercase);
    let key = upper.as_deref().unwrap_or("[A-Z][A-Z0-9]+");
    let subject = upper
        .as_ref()
        .map_or_else(|| text.to_owned(), |_| text.to_ascii_uppercase());

    first_group(
        &format!(r"(?:^|[^A-Za-z0-9])({key}-\d+)(?![A-Za-z0-9])"),
        &subject,
    )
}

/// The base to diff against: `--base`, else the PR's base when it is not the default branch, else the branch below in the stack, else the default branch.
fn base_of(
    env: &Env,
    ask: &Ask<'_>,
    repo: Option<&str>,
    branch: &str,
    pr_base: Option<&str>,
) -> Option<String> {
    let default_branch = repo.map_or_else(
        || Some("main".to_owned()),
        |name| {
            ob_cmd::default_branch(env, name, |bare| {
                git::run(bare, &["symbolic-ref", "--short", "HEAD"])
            })
        },
    )?;

    if let Some(named) = ask.base {
        return Some(named.to_owned());
    }

    if let Some(base_ref) = pr_base.filter(|name| *name != default_branch) {
        return Some(format!("origin/{base_ref}"));
    }
    let stacked = match repo {
        Some(name) => below(&env.root, name, branch).ok()?,
        None => None,
    };

    Some(stacked.unwrap_or_else(|| format!("origin/{default_branch}")))
}

/// The folders `personaDirs` names, and then this repo's own, as persona files.
fn local_personas(
    env: &Env,
    host: &Host<'_>,
    layers: &ob_config::RootLayers,
    local_dir: &Path,
) -> Vec<PersonaFile> {
    let shared = layers
        .to_json()
        .get("personaDirs")
        .and_then(Value::as_array)
        .map_or_default(|dirs| {
            dirs.iter()
                .filter_map(Value::as_str)
                .flat_map(|dir| {
                    let folder = expand(dir, host, &env.root);

                    sorted_entries(&folder)
                        .into_iter()
                        .filter(|entry| entry.starts_with("persona-"))
                        .filter_map(move |entry| persona_at(&folder, &entry))
                })
                .collect::<Vec<_>>()
        });
    let own = sorted_entries(local_dir)
        .into_iter()
        .filter_map(|entry| persona_at(local_dir, &entry));

    personas_in(shared.into_iter().chain(own).collect(), Source::Local)
}

/// How many subagents run at once: `review.maxParallel`, else the agent gate's limit, else the harness's. None when the gate is on with no usable limit.
fn parallel(layers: &ob_config::RootLayers, max_parallel: Option<u64>) -> Option<u64> {
    let json = layers.to_json();
    let gate = json.get("agentGate");
    let gate_on = gate
        .and_then(|found| found.get("enabled"))
        .and_then(Value::as_bool)
        == Some(true);
    let gated = if gate_on {
        gate.and_then(|found| found.get("maxRunning"))
            .and_then(whole)?
    } else {
        HARNESS_SUBAGENT_CAP
    };

    Some(
        max_parallel
            .filter(|found| *found > 0)
            .unwrap_or(gated)
            .min(HARNESS_SUBAGENT_CAP),
    )
}

/// What the branch changed against its base.
struct Diff {
    base: String,
    working_tree: bool,
    head: String,
    tree: String,
    range: Vec<String>,
    names: Vec<String>,
    patch: String,
    stat: String,
}

/// The diff of the branch (or, with no commits ahead, of the working tree) against `base`.
fn diff_of(top: &Path, base: String) -> Option<Diff> {
    if let Some(target) = base.strip_prefix("origin/") {
        drop(git_in(top, &["fetch", "origin", target, "--quiet"]));
    }
    let ahead = count(&must(
        top,
        &["rev-list", "--count", &format!("{base}..HEAD")],
    )?);
    let working_tree = ahead == 0 && !git_in(top, &["status", "--porcelain"]).stdout.is_empty();
    let (tree, range): (String, Vec<String>) = if working_tree {
        let snapshot =
            ob_turn::snapshot::worktree_tree(top, &ob_turn::snapshot::Options::default())?;
        let merge_base = must(top, &["merge-base", &base, "HEAD"])?;

        (snapshot.clone(), vec![merge_base, snapshot])
    } else {
        (
            git_in(top, &["rev-parse", &format!("HEAD^{{{}}}", "tree")]).stdout,
            vec!["--merge-base".to_owned(), base.clone(), "HEAD".to_owned()],
        )
    };
    let refs: Vec<&str> = range.iter().map(String::as_str).collect();
    let names = must(top, &[&["diff", "--name-only"], refs.as_slice()].concat())?
        .split('\n')
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    let patch = must(top, &[&["diff"], refs.as_slice()].concat())?;
    let stat = git_in(top, &[&["diff", "--stat"], refs.as_slice()].concat()).stdout;

    Some(Diff {
        base,
        working_tree,
        head: git_in(top, &["rev-parse", "HEAD"]).stdout,
        tree,
        range,
        names,
        patch,
        stat,
    })
}

/// The folder the review files go in: `--out`, else one under the temp folder named for the branch and head.
fn out_dir_of(ask: &Ask<'_>, host: &Host<'_>, branch: &str, diff: &Diff) -> String {
    ask.out.map_or_else(
        || {
            let name = format!(
                "mob-{}-{}{}",
                branch.replace('/', "-"),
                diff.head.chars().take(7).collect::<String>(),
                if diff.working_tree { "-wt" } else { "" }
            );

            host.tmp.join(name).display().to_string()
        },
        str::to_owned,
    )
}

fn reviewer_role(layers: &ob_config::RootLayers, repo: Option<&str>) -> Option<Value> {
    layers
        .json_for_repo(repo)
        .pointer("/agentRoles/reviewer")
        .cloned()
}

/// The personas whose skill the checkout turns off, each with the provider that is off.
fn disabled_personas(host: &Host<'_>, top: &Path) -> Vec<(&'static str, &'static str)> {
    (host.disabled)(top)
        .into_iter()
        .filter_map(|(skill, provider)| Some((skill.strip_prefix("persona-")?, provider)))
        .collect()
}

impl Settings {
    fn panel<'a>(&'a self, providers: Registry, disabled: &'a [(&'a str, &'a str)]) -> Config<'a> {
        Config {
            providers,
            personas: self.personas.as_deref(),
            exclude: &self.exclude,
            disabled,
            local: &self.local,
        }
    }
}

/// The plan as JSON text, after its files are written. None when something it reads is missing or odd.
fn plan(env: &Env, ask: &Ask<'_>, io: &Io<'_>, host: &Host<'_>) -> Option<String> {
    let top = PathBuf::from(git_in(&env.cwd, &["rev-parse", "--show-toplevel"]).stdout);

    if top.as_os_str().is_empty() {
        return None;
    }
    let repo = ob_env::env::repo_of(&env.root, &top);
    let layers = ob_config::load_root_layers(&env.root.join("config.yml"), env.vocabulary).ok()?;
    let config =
        ob_config::load_config_file(&top.join("overbridge.yml"), repo.as_deref(), &layers, None)
            .ok()?;
    let review = settings(config.get("review")?, host.reviewers.local)?;
    let branch = git_in(&top, &["rev-parse", "--abbrev-ref", "HEAD"]).stdout;
    let (pr, pr_body) = read_pr(host, &top).map(without_body).unzip();
    let pr_body = pr_body.flatten();
    let item = item_of(&config, &branch, pr_text(pr.as_ref(), "title"));
    let pr_base = pr_text(pr.as_ref(), "baseRefName");
    let diff = diff_of(&top, base_of(env, ask, repo.as_deref(), &branch, pr_base)?)?;
    let names: Vec<&str> = diff.names.iter().map(String::as_str).collect();
    let files = changed_files(&diff.patch, &names);
    let built_files = personas_in(host.package.as_deref().map(built_in)?, Source::Built);
    let local_files = local_personas(env, host, &layers, &top.join(&review.local_dir));
    let disabled = disabled_personas(host, &top);
    let panel = panel::select(
        &review.panel(host.providers, &disabled),
        &built_files,
        &local_files,
        &files,
        item.is_some(),
    )
    .ok()?;
    let reviewed = env
        .name
        .as_deref()
        .and_then(|ws| reviewed_tree(&env.meta(), ws, &top.display().to_string()));
    let already_reviewed = reviewed.as_deref() == Some(diff.tree.as_str());

    if env.name.is_some() && review.record && (already_reviewed || names.is_empty()) {
        return None;
    }
    let wave_names: Vec<String> = panel
        .personas
        .iter()
        .map(|entry| entry.name.clone())
        .chain(panel.code_review.then(|| "code-review".to_owned()))
        .collect();
    let out_dir = out_dir_of(ask, host, &branch, &diff);
    let io_dir = env.cwd.join(&out_dir);
    let refs: Vec<&str> = diff.range.iter().map(String::as_str).collect();
    let behind_info = behind(&top, &diff.base, &refs);
    let own = diff.working_tree || is_own(&top, &diff.base);

    write_inputs(&io_dir, &diff, &names)?;
    let issue = issue_of(host, &top, &config, item.as_deref());
    write_context(&io_dir, pr.as_ref(), pr_body.as_deref(), issue.as_ref())?;
    let comments = comment_files(host, &top, &io_dir, pr.as_ref(), diff.working_tree);
    let changed: usize = files.iter().map(|file| file.lines.len()).sum();
    let plan = Plan {
        empty: Flag(names.is_empty()),
        scope: Scope {
            mode: if diff.working_tree {
                "working-tree"
            } else {
                "branch"
            },
            dir: out_dir,
            files: names.len(),
            stat: diff
                .stat
                .split('\n')
                .rfind(|line| !line.is_empty())
                .unwrap_or_default()
                .to_owned(),
            base: diff.base,
            branch,
            head: diff.head,
            tree: diff.tree,
        },
        size: Size {
            lines: changed,
            split: changed >= SPLIT_LINES,
        },
        own: Flag(own),
        already_reviewed: Flag(already_reviewed),
        pr,
        comments,
        item,
        panel: panel.from,
        personas: panel.personas,
        reviewer_role: reviewer_role(&layers, repo.as_deref()),
        skipped: panel.skipped,
        code_review: Flag(panel.code_review),
        local: panel
            .local
            .iter()
            .map(|(one, runs)| (one.id.to_owned(), Value::Bool(*runs)))
            .collect(),
        started_at: io.now_ms,
        waves: waves(&wave_names, parallel(&layers, review.max_parallel)?),
        trigger: ask.trigger.map(str::to_owned),
        behind: behind_info,
    };
    let text = serde_json::to_string(&plan).ok()?;

    write_plan(env, host.reviewers.local, &io_dir, text)
}

fn write_plan(env: &Env, local: &[LocalReviewer], io_dir: &Path, text: String) -> Option<String> {
    write_file(&io_dir.join("plan.json"), &format!("{text}\n")).then_some(())?;
    progress::start(env, local, io_dir, &text);

    Some(text)
}

/// Prepare the review folder and write the changed file names and the patch in it.
fn write_inputs(io_dir: &Path, diff: &Diff, names: &[&str]) -> Option<()> {
    (prepare(io_dir)
        && write_file(&io_dir.join("files.txt"), &lines_text(&names.join("\n")))
        && write_file(&io_dir.join("diff.patch"), &lines_text(&diff.patch)))
    .then_some(())
}

/// The PR without its description, and the description: that goes to `context.md` only, since the plan
/// is printed into the calling thread.
fn without_body(mut pr: Value) -> (Value, Option<String>) {
    let body = pr
        .as_object_mut()
        .and_then(|held| held.shift_remove("body"))
        .and_then(|body| body.as_str().map(str::to_owned));
    (pr, body)
}

/// The issue of the work item, when its id is a number.
fn issue_of(host: &Host<'_>, top: &Path, config: &Value, item: Option<&str>) -> Option<GhItem> {
    let number = ob_tickets::github::issue_number(item?)?;

    (host.issue)(top, project_of(config), number)
}

fn project_of(config: &Value) -> Option<&str> {
    config.get("projectManagement")?.get("project")?.as_str()
}

/// Write the panel's shared context, or drop an earlier round's when there is none.
fn write_context(
    io_dir: &Path,
    pr: Option<&Value>,
    body: Option<&str>,
    issue: Option<&GhItem>,
) -> Option<()> {
    let text = context::text(pr, body, issue);
    let path = io_dir.join("context.md");
    if let Some(text) = text {
        return write_file(&path, &text).then_some(());
    }
    drop(std::fs::remove_file(path));
    Some(())
}

/// Write each comment reviewer's comments on the PR in the folder and count them, under its id. None of them
/// for a working tree or a branch with no PR.
fn comment_files(
    host: &Host<'_>,
    top: &Path,
    io_dir: &Path,
    pr: Option<&Value>,
    working_tree: bool,
) -> Map<String, Value> {
    host.reviewers
        .comments
        .iter()
        .map(|one| {
            let count = comment_file(host, top, io_dir, (pr, working_tree), one);

            (one.id.to_owned(), Value::from(count))
        })
        .collect()
}

fn comment_file(
    host: &Host<'_>,
    top: &Path,
    io_dir: &Path,
    (pr, working_tree): (Option<&Value>, bool),
    reviewer: &CommentReviewer,
) -> usize {
    let number = pr
        .and_then(|found| found.get("number"))
        .and_then(Value::as_u64);
    let Some(number) = number.filter(|_| !working_tree) else {
        return 0;
    };
    let text = comment_text(host, top, number, reviewer);
    let file = io_dir.join(format!("{}.jsonl", reviewer.id));

    write_file(&file, &lines_text(&text));

    if text.is_empty() {
        0
    } else {
        text.split('\n').count()
    }
}

/// The branch directly below `branch` in its local gh-stack. An error is a catalog that cannot be read.
fn below(root: &Path, repo: &str, branch: &str) -> Result<Option<String>, ob_stacks::StackError> {
    let stacks = ob_stacks::local_stacks(root, repo)?;
    let layers =
        ob_stacks::containing(&stacks, branch).map_or_default(|stack| stack.layers.as_slice());
    let Some(at) = layers.iter().position(|layer| layer.branch == branch) else {
        return Ok(None);
    };

    Ok(at
        .checked_sub(1)
        .and_then(|prev| layers.get(prev))
        .map(|layer| layer.branch.clone()))
}
