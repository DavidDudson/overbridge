//! `overbridge layout`: the tmux script a fresh session is built from (`layout` in `src/commands.ts`, `src/layout.ts`).
//!
//! The tabs are data (`TabSpec`): the orchestration tabs, then one per workspace that is not iceboxed. The script and the
//! server config are rendered by `ob_mux::script`. A tab resumes its agent when a transcript of it exists.

use std::path::Path;

use ob_mux::layout::{PaneSpec, TabSpec};
use ob_mux::script::{Leader, render};
use serde_json::{Map, Value};

use crate::Ctx;
use crate::failure::Failure;
use crate::host::session_name;
use crate::state::{agent_of, js_key_order, mapping_or_empty, read_state_value, repo_names};

type Record = Map<String, Value>;

const SIDEBAR_WIDTH: u32 = 60;
const TOP_ROWS: u32 = 3;
const TURNS_ROWS: u32 = 6;

/// The tabs for work across workspaces, in order: the tab and the `overbridge` pane that replaces Claude, if any.
pub(crate) const ORCHESTRATION: [(&str, Option<&str>); 7] = [
    ("@root", None),
    ("@work", Some("worklist")),
    ("@prs", Some("prs")),
    ("@requests", Some("requests")),
    ("@local-review", Some("local-review-pane")),
    ("@perf", Some("perf")),
    ("@explore", Some("explore")),
];

/// What a tab opens with.
struct Options {
    resume: bool,
    focus: bool,
    agent_dir: Option<String>,
    /// The agent's first message.
    prompt: Option<String>,
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

const fn pane(name: String, cwd: String, command: Vec<String>) -> PaneSpec {
    PaneSpec {
        name,
        cwd,
        command,
        size: None,
        frame: false,
        percent: None,
    }
}

fn then(own: &[String], words: &[&str]) -> Vec<String> {
    own.iter()
        .cloned()
        .chain(words.iter().map(|word| (*word).to_owned()))
        .collect()
}

/// The agent's own words after the `--` `overbridge claude` drops: `--continue`, then the first message after its own `--`.
fn agent_extra(resume: bool, prompt: Option<&str>) -> Vec<String> {
    let mut words = Vec::new();

    if resume {
        words.push("--continue".to_owned());
    }
    if let Some(text) = prompt.filter(|text| !text.is_empty()) {
        words.extend(["--".to_owned(), text.to_owned()]);
    }
    if !words.is_empty() {
        words.insert(0, "--".to_owned());
    }

    words
}

fn workspace_tab(ctx: &Ctx<'_>, name: &str, width: u32, opts: &Options) -> TabSpec {
    let own = own_command(ctx);
    let dir = text(&ctx.env.root.join(name));
    let mut claude = then(&own, &["claude", name]);
    claude.extend(agent_extra(opts.resume, opts.prompt.as_deref()));

    let mut sidebar = pane(
        "sidebar".to_owned(),
        dir.clone(),
        then(&own, &["sidebar", "--ws", name]),
    );
    sidebar.size = Some(width);

    let mut top = pane(
        "top".to_owned(),
        dir.clone(),
        then(&own, &["top", "--ws", name]),
    );
    top.size = Some(TOP_ROWS);

    let mut main = pane(
        format!("{name} · claude"),
        opts.agent_dir.clone().unwrap_or_else(|| dir.clone()),
        claude,
    );
    main.frame = true;

    let mut side = pane(
        format!("{name} · diff"),
        dir.clone(),
        then(&own, &["diff", "pane", "--ws", name]),
    );
    side.frame = true;

    let mut turns = pane(
        format!("{name} · turns"),
        dir,
        then(&own, &["turns", "--ws", name]),
    );
    turns.size = Some(TURNS_ROWS);
    turns.frame = true;

    TabSpec {
        name: name.to_owned(),
        focus: opts.focus,
        sidebar,
        top: Some(top),
        main,
        side: Some(side),
        turns: Some(turns),
    }
}

/// The tab the keepers reopen for orchestration tab `tab` (`orchestrationTabSpec`): focused, never resumed.
pub(crate) fn orchestration_spec(
    ctx: &Ctx<'_>,
    tab: &str,
    own_pane: Option<&str>,
) -> Result<TabSpec, Failure> {
    let width = sidebar_width(&repos_table(ctx)?)?;
    let opts = Options {
        resume: false,
        focus: true,
        agent_dir: None,
        prompt: None,
    };

    Ok(orchestration_tab(ctx, tab, own_pane, width, &opts))
}

fn orchestration_tab(
    ctx: &Ctx<'_>,
    tab: &str,
    own_pane: Option<&str>,
    width: u32,
    opts: &Options,
) -> TabSpec {
    let own = own_command(ctx);
    let dir = text(&ctx.env.root);
    let (name, command) = own_pane.map_or_else(
        || {
            let mut claude = then(&own, &["claude", tab]);
            if opts.resume {
                claude.push("--continue".to_owned());
            }
            (format!("{tab} · claude"), claude)
        },
        |word| (format!("{tab} · {word}"), then(&own, &[word])),
    );
    let mut main = pane(name, dir.clone(), command);
    main.frame = own_pane.is_none();

    let mut sidebar = pane(
        "sidebar".to_owned(),
        dir,
        then(&own, &["sidebar", "--ws", tab]),
    );
    sidebar.size = Some(width);

    TabSpec {
        name: tab.to_owned(),
        focus: opts.focus,
        sidebar,
        top: None,
        main,
        side: None,
        turns: None,
    }
}

/// The program that runs overbridge in the panes: `OVERBRIDGE_SELF` split on spaces, else this executable.
pub(crate) fn own_command(ctx: &Ctx<'_>) -> Vec<String> {
    (ctx.var)("OVERBRIDGE_SELF")
        .filter(|own| !own.is_empty())
        .map_or_else(
            || {
                vec![
                    std::env::current_exe()
                        .map_or_else(|_unknown| "ob".to_owned(), |path| text(&path)),
                ]
            },
            |own| own.split(' ').map(str::to_owned).collect(),
        )
}

/// The directory Claude keeps transcripts in for sessions started in `dir`.
fn transcript_dir(ctx: &Ctx<'_>, dir: &str) -> Option<std::path::PathBuf> {
    let base = (ctx.var)("CLAUDE_CONFIG_DIR")
        .filter(|configured| !configured.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| (ctx.var)("HOME").map(|home| Path::new(&home).join(".claude")))?;
    let folder: String = dir
        .chars()
        .flat_map(|letter| {
            let kept = letter.is_ascii_alphanumeric();
            std::iter::repeat_n(
                if kept { letter } else { '-' },
                if kept { 1 } else { letter.len_utf16() },
            )
        })
        .collect();

    Some(base.join("projects").join(folder))
}

fn has_transcript(ctx: &Ctx<'_>, dir: &str) -> bool {
    transcript_dir(ctx, dir)
        .and_then(|path| std::fs::read_dir(path).ok())
        .is_some_and(|mut entries| {
            entries.any(|entry| {
                entry.is_ok_and(|found| found.file_name().to_string_lossy().ends_with(".jsonl"))
            })
        })
}

/// The folder a workspace's agent starts in: the first repo's worktree, the workspace folder for agy, for none, or
/// when only the workspace folder holds transcripts.
pub(crate) fn agent_dir(ctx: &Ctx<'_>, name: &str, repos: &[String], agent: &str) -> String {
    let home = text(&ctx.env.root.join(name));

    match repos.first() {
        Some(first) if agent != "agy" => {
            let repo = text(&ctx.env.root.join(name).join(first));
            if !has_transcript(ctx, &repo) && has_transcript(ctx, &home) {
                home
            } else {
                repo
            }
        }
        Some(_) | None => home,
    }
}

/// Whether `ws`'s agent has a conversation to `--continue`: agy starts afresh by itself when it has nothing to continue, and Claude
/// exits at once with "no conversation found" when there is none (`canResume` in `src/layout.ts`).
pub(crate) fn can_resume(ctx: &Ctx<'_>, ws: &str, repos: &[String], agent: &str) -> bool {
    agent == "agy" || has_transcript(ctx, &agent_dir(ctx, ws, repos, agent))
}

/// The tab `overbridge tab` opens for workspace `name`: its agent starts on `prompt`, and in the folder it keeps its conversation in.
pub(crate) fn tab_spec(
    ctx: &Ctx<'_>,
    name: &str,
    record: &Record,
    prompt: Option<&str>,
    resume: bool,
) -> Result<TabSpec, Failure> {
    let width = sidebar_width(&repos_table(ctx)?)?;
    let agent = agent_of(record)?;
    let repos = repo_names(record)?;
    let opts = Options {
        resume,
        focus: true,
        agent_dir: Some(agent_dir(ctx, name, &repos, &agent)),
        prompt: prompt.map(str::to_owned),
    };

    Ok(workspace_tab(ctx, name, width, &opts))
}

/// `[sidebar] width`: an integer from 12 to 200, a float with a whole value counting as one (`Number.isInteger`); a `sidebar` that is not a table sets nothing.
fn sidebar_width(table: &toml::Table) -> Result<u32, Failure> {
    let bad = || Failure::say("repos.toml: sidebar.width must be an integer from 12 to 200");
    let Some(toml::Value::Table(section)) = table.get("sidebar") else {
        return Ok(SIDEBAR_WIDTH);
    };
    let in_range = |columns: u32| (12..=200).contains(&columns);

    match section.get("width") {
        None => Ok(SIDEBAR_WIDTH),
        Some(toml::Value::Integer(width)) => u32::try_from(*width)
            .ok()
            .filter(|columns| in_range(*columns))
            .ok_or_else(bad),
        // a float prints without a fraction or exponent only when its value is whole
        Some(toml::Value::Float(width)) => format!("{width}")
            .parse::<u32>()
            .ok()
            .filter(|columns| in_range(*columns))
            .ok_or_else(bad),
        Some(
            toml::Value::String(_)
            | toml::Value::Boolean(_)
            | toml::Value::Datetime(_)
            | toml::Value::Array(_)
            | toml::Value::Table(_),
        ) => Err(bad()),
    }
}

pub(crate) const BAD_LEADER: &str = "repos.toml: keys.leader must be \"off\", or \"ctrl-\" or \"alt-\" and then \"space\" or a free letter (not ctrl-c, d, z, h, i, j, l, m or alt-w), such as \"ctrl-space\"";

/// Whether `[keys] leader` is set to something that is neither `off` nor a leader that is free to take.
fn bad_leader(table: &toml::Table) -> bool {
    match table
        .get("keys")
        .and_then(toml::Value::as_table)
        .and_then(|keys| keys.get("leader"))
    {
        None => false,
        Some(toml::Value::String(text)) => text != "off" && Leader::parse(text).is_none(),
        Some(
            toml::Value::Integer(_)
            | toml::Value::Float(_)
            | toml::Value::Boolean(_)
            | toml::Value::Datetime(_)
            | toml::Value::Array(_)
            | toml::Value::Table(_),
        ) => true,
    }
}

/// `repos.toml` as a table; empty when there is no file.
pub(crate) fn repos_table(ctx: &Ctx<'_>) -> Result<toml::Table, Failure> {
    match std::fs::read_to_string(ctx.env.root.join("repos.toml")) {
        Ok(content) => content.parse().map_err(|fault: toml::de::Error| {
            Failure::say(format!("repos.toml: {}", fault.message()))
        }),
        Err(_missing) => Ok(toml::Table::new()),
    }
}

/// The repos a record claims as `Object.keys(record.repos ?? {})` lists them: a string or an array has one key per element.
fn claimed_repos(record: &Record) -> Vec<String> {
    match record.get("repos") {
        Some(Value::Object(repos)) => js_key_order(repos).into_iter().cloned().collect(),
        Some(Value::Array(items)) => (0..items.len()).map(|index| index.to_string()).collect(),
        Some(Value::String(text)) => (0..text.encode_utf16().count())
            .map(|index| index.to_string())
            .collect(),
        Some(Value::Null | Value::Bool(_) | Value::Number(_)) | None => Vec::new(),
    }
}

/// The workspaces that get a tab: name, agent and where the agent starts.
pub(crate) type Tabbed = Vec<(String, String, String)>;

/// Every workspace that gets a tab, in the sidebar's order, with the agent it runs and where that agent starts.
pub(crate) fn tabbed(ctx: &Ctx<'_>) -> Result<Tabbed, Failure> {
    let state = read_state_value(ctx)?;
    let all = state
        .as_ref()
        .and_then(|root| root.get("workspaces"))
        .and_then(Value::as_object);
    let mut names: Vec<&String> = all.map_or_else(Vec::new, js_key_order);

    if names.is_empty() {
        return Err(Failure::say(
            "no workspaces yet; create one with `overbridge new`",
        ));
    }
    names.sort_by(|left, right| ob_cli::natural::compare(left, right));

    let mut out = Vec::new();
    for name in names {
        let record = mapping_or_empty(all.and_then(|found| found.get(name)));

        if record.get("iceboxed").is_some() {
            continue;
        }
        let agent = agent_of(&record)?;
        let repos = claimed_repos(&record);
        let start = agent_dir(ctx, name, &repos, &agent);
        out.push((name.clone(), agent, start));
    }
    Ok(out)
}

/// What a fresh session is built from.
pub(crate) struct Planned {
    /// The tmux script that opens every tab.
    pub(crate) script: String,
    /// The leader chord of the server config; none for `[keys] leader = "off"`.
    pub(crate) leader: Option<Leader>,
}

/// The configured leader: `ctrl-space` unless `off`, or unless the setting is bad, which warns and uses the default.
pub(crate) fn leader_of(table: &toml::Table) -> Option<Leader> {
    let default = || Leader {
        ctrl: true,
        key: "space".to_owned(),
    };

    match table
        .get("keys")
        .and_then(toml::Value::as_table)
        .and_then(|keys| keys.get("leader"))
    {
        Some(toml::Value::String(text)) if text == "off" => None,
        Some(toml::Value::String(text)) => Some(Leader::parse(text).unwrap_or_else(default)),
        Some(
            toml::Value::Integer(_)
            | toml::Value::Float(_)
            | toml::Value::Boolean(_)
            | toml::Value::Datetime(_)
            | toml::Value::Array(_)
            | toml::Value::Table(_),
        )
        | None => Some(default()),
    }
}

/// The script of a fresh session over `tabs`, and its leader; a bad leader is warned about, not refused.
pub(crate) fn plan(ctx: &mut Ctx<'_>, tabs: &Tabbed) -> Result<Planned, Failure> {
    let table = repos_table(ctx)?;
    let width = sidebar_width(&table)?;
    if bad_leader(&table) {
        drop(writeln!(
            ctx.err,
            "overbridge: {BAD_LEADER}; using the default leader"
        ));
    }

    let mut specs = Vec::new();
    let root_dir = text(&ctx.env.root);

    for (index, (tab, own_pane)) in ORCHESTRATION.iter().enumerate() {
        let resume = own_pane.is_none() && has_transcript(ctx, &root_dir);
        let opts = Options {
            resume,
            focus: index == 0,
            agent_dir: None,
            prompt: None,
        };
        specs.push(orchestration_tab(ctx, tab, *own_pane, width, &opts));
    }
    for (name, agent, start) in tabs {
        let resume = agent == "agy" || has_transcript(ctx, start);
        let opts = Options {
            resume,
            focus: false,
            agent_dir: Some(start.clone()),
            prompt: None,
        };
        specs.push(workspace_tab(ctx, name, width, &opts));
    }

    Ok(Planned {
        script: render(&session_name(ctx.var), &specs),
        leader: leader_of(&table),
    })
}

/// `overbridge layout`: print the tmux script of a fresh session.
pub(crate) fn run(ctx: &mut Ctx<'_>) -> Result<(), Failure> {
    drop(writeln!(ctx.err, "layout: generated tmux script"));
    let tabs = tabbed(ctx)?;
    let planned = plan(ctx, &tabs)?;

    // a closed stdout ends the script early and is not an error of the command
    drop(write!(ctx.out, "{}", planned.script));
    Ok(())
}
