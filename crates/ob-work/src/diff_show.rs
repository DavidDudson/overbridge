//! `overbridge diff [--turn] [--relaxed] [--full | --side-by-side] [--keep kinds] [--hide-imports] [--stats] [--ws name]`: each claimed
//! repo's diff, printed once, as `diff` of `src/panes.ts` does. The branch scope compares the worktree with the merge base of HEAD and
//! the default branch; the turn scope compares the tree recorded when the last prompt began with the tree now. The focused mode (the
//! default) collapses noise; the full mode draws the whole diff with difftastic, else delta, else git (`diff_render`).
//!
//! `--toggle scope|mode|context` flips one switch of the saved view instead, and `--overlay` opens the viewer overlay.
//! The command is total: nothing here is left to TypeScript. A config that does not load gives the default settings, so a bad
//! config never hides a diff, and a git that fails in the focused mode shows the plain render instead.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use ob_cli::Env;
use ob_config::Json;
use ob_diff::{FocusOptions, Noise, focused_diff, focused_stats};
use ob_turn::diffcache::{MIN_CONTEXT, focused_diff_args, read_cached_diff, write_cached_diff};
use ob_turn::snapshot::read_start;
use serde_json::Value;

use crate::diff_facts::parse_output;
use crate::diff_git::DiffGit;
use crate::diff_overlay::Overlay;
use crate::diff_render::{Place, Render, Tool, ignores_comments, pick_tool, render_repo};
use crate::diff_toggle::toggle;
use crate::diff_ws::workspace;
use crate::node_args::{Parsed, parse};
use crate::{Exit, Io};

/// The most a `git diff` may take.
const DIFF_LIMIT: Duration = Duration::from_secs(60);

/// The most difftastic may take (`TIMEOUT_MS` of `src/difft-facts.ts`).
const FACTS_LIMIT: Duration = Duration::from_secs(30);

const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const GREEN: &str = "\x1b[32m";
const RED: &str = "\x1b[31m";
const RESET: &str = "\x1b[0m";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Scope {
    #[default]
    Branch,
    Turn,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Output {
    #[default]
    Diff,
    Stats,
}

/// The options with no value, and the ones that take one.
const FLAGS: &[&str] = &[
    "side-by-side",
    "follow",
    "overlay",
    "focused",
    "full",
    "turn",
    "relaxed",
    "hide-imports",
    "stats",
];
const VALUES: &[&str] = &["ws", "toggle", "keep"];

/// How much of the diff shows: the focused mode, the whole diff inline, or the whole diff side by side (a view of the whole diff).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Layout {
    #[default]
    Focused,
    Full,
    SideBySide,
}

#[derive(Debug, Default)]
struct Flags {
    scope: Scope,
    output: Output,
    relaxed: bool,
    hide_imports: bool,
    layout: Layout,
    keep: HashSet<Noise>,
}

impl Flags {
    fn turn(&self) -> bool {
        self.scope == Scope::Turn
    }

    fn stats(&self) -> bool {
        self.output == Output::Stats
    }

    fn full(&self) -> bool {
        self.layout != Layout::Focused
    }
}

/// The noise kinds, as `--keep` names them.
fn noise_kinds() -> String {
    Noise::ALL.map(Noise::as_str).join(", ")
}

/// The flags the words hold; the error is what TypeScript says after `overbridge: `.
fn flags_of(found: &Parsed) -> Result<Flags, String> {
    let names: Vec<&str> = found
        .value("keep")
        .unwrap_or_default()
        .split(',')
        .filter(|name| !name.is_empty())
        .collect();
    let kinds = names
        .iter()
        .map(|name| {
            Noise::ALL
                .into_iter()
                .find(|noise| noise.as_str() == *name)
                .ok_or_else(|| {
                    format!(
                        "--keep: unknown noise {}; use {}",
                        serde_json::to_string(name).unwrap_or_default(),
                        noise_kinds()
                    )
                })
        })
        .collect::<Result<HashSet<_>, _>>()?;
    let full = found.has("full") || found.has("side-by-side");

    if found.has("focused") && full {
        return Err("--focused conflicts with --full and --side-by-side".to_owned());
    }
    let needs_focus = |held: bool, flag: &str| {
        if held && full {
            Err(format!("{flag} needs the focused mode (drop --full)"))
        } else {
            Ok(())
        }
    };

    needs_focus(!names.is_empty(), "--keep")?;
    needs_focus(found.has("hide-imports"), "--hide-imports")?;
    needs_focus(found.has("stats"), "--stats")?;

    Ok(Flags {
        scope: if found.has("turn") {
            Scope::Turn
        } else {
            Scope::Branch
        },
        output: if found.has("stats") {
            Output::Stats
        } else {
            Output::Diff
        },
        relaxed: found.has("relaxed"),
        hide_imports: found.has("hide-imports"),
        layout: if found.has("side-by-side") {
            Layout::SideBySide
        } else if full {
            Layout::Full
        } else {
            Layout::Focused
        },
        keep: kinds,
    })
}

#[derive(Debug, Clone, Copy, Default)]
struct Numstat {
    files: u64,
    added: u64,
    deleted: u64,
}

impl Numstat {
    /// Totals from `git diff --numstat`: one row per file, `-` counts (binary files) adding nothing.
    fn parse(text: &str) -> Self {
        text.lines().fold(Self::default(), |total, line| {
            let mut cells = line.splitn(3, '\t');
            let (Some(added), Some(deleted), Some(_)) = (cells.next(), cells.next(), cells.next())
            else {
                return total;
            };
            let count = |cell: &str| match cell {
                "-" => Some(0),
                digits
                    if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) =>
                {
                    digits.parse::<u64>().ok()
                }
                _ => None,
            };

            match (count(added), count(deleted)) {
                (Some(added), Some(deleted)) => Self {
                    files: total.files.saturating_add(1),
                    added: total.added.saturating_add(added),
                    deleted: total.deleted.saturating_add(deleted),
                },
                _ => total,
            }
        })
    }

    const fn plus(self, other: Self) -> Self {
        Self {
            files: self.files.saturating_add(other.files),
            added: self.added.saturating_add(other.added),
            deleted: self.deleted.saturating_add(other.deleted),
        }
    }
}

/// `3 files +68 −14`, additions green and deletions red.
fn stats_text(stat: Numstat) -> String {
    format!(
        "{} file{} {GREEN}+{}{RESET} {RED}\u{2212}{}{RESET}",
        stat.files,
        if stat.files == 1 { "" } else { "s" },
        stat.added,
        stat.deleted
    )
}

/// The header line every diff starts with: what is shown, how many files changed, and the lines added and deleted.
fn header_line(flags: &Flags, stat: Numstat, repo: Option<&str>) -> String {
    let scope = if flags.turn() { "last turn" } else { "branch" };
    let mode = if flags.full() { "full" } else { "focused" };
    let relaxed = if flags.relaxed && !flags.full() {
        " \u{b7} relaxed"
    } else {
        ""
    };
    let name = repo.map_or_else(String::new, |name| format!("{name} \u{b7} "));

    format!(
        "{BOLD}{name}{scope} \u{b7} {mode}{relaxed}{RESET} \u{b7} {}{DIM}  (t: turn/branch, v: focused/full, c: relaxed){RESET}",
        stats_text(stat)
    )
}

/// The repo's `diff` settings.
#[derive(Debug, Clone)]
pub(crate) struct Settings {
    pub(crate) generated: Vec<String>,
    pub(crate) context: u32,
    pub(crate) relaxed: u32,
}

impl Settings {
    /// What a config that does not load gives, so a bad config never hides a diff.
    pub(crate) const fn defaults() -> Self {
        Self {
            generated: Vec::new(),
            context: 1,
            relaxed: 3,
        }
    }

    fn of(config: &Json) -> Option<Self> {
        let count = |key: &str, kept: u32| {
            config
                .pointer(&format!("/diff/{key}"))
                .map_or(Some(kept), |number| {
                    number.as_u64().and_then(|count| u32::try_from(count).ok())
                })
        };
        let generated = config
            .pointer("/diff/generated")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |list| {
                list.iter()
                    .filter_map(|glob| glob.as_str().map(str::to_owned))
                    .collect()
            });

        Some(Self {
            generated,
            context: count("context", 1)?,
            relaxed: count("relaxedContext", 3)?,
        })
    }
}

/// Everything one run reads.
struct Ctx<'a> {
    env: &'a Env,
    git: &'a dyn DiffGit,
    ws: &'a str,
    flags: &'a Flags,
    layers: Option<ob_config::RootLayers>,
    start: Option<Vec<(String, String)>>,
    columns: usize,
    tool: Tool,
    ignore_comments: bool,
}

/// The repo's diff settings under the root layers and its owner's; the defaults when its config does not load, so a bad config never hides a diff.
fn settings(ctx: &Ctx<'_>, dir: &Path, repo: &str) -> Settings {
    let Some(layers) = ctx.layers.as_ref() else {
        return Settings::defaults();
    };
    let owner = ob_cli::repos::owner_of(ctx.env, layers, repo).flatten();

    ob_config::load_config_file(
        &dir.join("overbridge.yml"),
        Some(repo),
        layers,
        owner.as_deref(),
    )
    .ok()
    .and_then(|config| Settings::of(&config))
    .unwrap_or_else(Settings::defaults)
}

/// The repo's diff settings under the root layers (None: no root config, so the defaults); None when a config only TypeScript reads is in play.
pub(crate) fn settings_in(
    layers: Option<&ob_config::RootLayers>,
    dir: &Path,
    repo: &str,
) -> Option<Settings> {
    let Some(layers) = layers else {
        return Some(Settings::defaults());
    };

    match ob_config::load_config_file(&dir.join("overbridge.yml"), Some(repo), layers, None) {
        Ok(config) => Settings::of(&config),
        Err(ob_config::ConfigError::Defer(_)) => None,
        Err(_) => Some(Settings::defaults()),
    }
}

/// The default branch of `repo`: its `repos.toml` entry, else the bare clone's HEAD; None when there is none.
pub(crate) fn default_branch(env: &Env, git: &dyn DiffGit, repo: &str) -> Option<String> {
    let data: toml::Table =
        toml::from_str(&std::fs::read_to_string(env.root.join("repos.toml")).ok()?).ok()?;
    let spec = data.get("repos")?.as_table()?.get(repo)?.as_table()?;

    if let Some(toml::Value::String(branch)) = spec.get("default_branch")
        && !branch.is_empty()
    {
        return Some(branch.clone());
    }
    let bare = env.root.join(".bare").join(format!("{repo}.git"));

    git.trimmed(&bare, &["symbolic-ref", "--short", "HEAD"])
        .filter(|branch| !branch.is_empty())
}

/// The two sides a repo's diff compares.
struct Sides {
    base: String,
    target: Option<String>,
}

/// What the repo's diff compares: the merge base and the worktree, or the recorded turn start and the tree now; None when there is nothing to show.
fn sides(ctx: &Ctx<'_>, dir: &Path, repo: &str) -> Option<Sides> {
    if ctx.flags.turn() {
        let base = ctx
            .start
            .as_ref()?
            .iter()
            .find(|(name, _)| name == repo)
            .map(|(_, tree)| tree.clone())?;

        return Some(Sides {
            target: Some(ctx.git.tree(dir)?),
            base,
        });
    }

    Some(Sides {
        base: branch_base(ctx.env, ctx.git, dir, repo),
        target: None,
    })
}

/// The merge base of HEAD and the default branch; HEAD when there is none.
pub(crate) fn branch_base(env: &Env, git: &dyn DiffGit, dir: &Path, repo: &str) -> String {
    default_branch(env, git, repo)
        .and_then(|branch| git.trimmed(dir, &["merge-base", "HEAD", &format!("origin/{branch}")]))
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| "HEAD".to_owned())
}

/// The root config's layers; Err when an owner layer or a config only TypeScript reads is in play, None when there is no config.
pub(crate) fn root_layers(env: &Env) -> Result<Option<ob_config::RootLayers>, ()> {
    match ob_config::load_root_layers(&env.root.join("config.yml")) {
        // an owner layer applies by the repo's registered remote, which TypeScript reads from repos.toml
        Ok(layers)
            if layers
                .to_json()
                .get("owners")
                .and_then(Value::as_object)
                .is_none_or(|owners| !owners.is_empty()) =>
        {
            Err(())
        }
        Ok(layers) => Ok(Some(layers)),
        Err(ob_config::ConfigError::Defer(_)) => Err(()),
        Err(_) => Ok(None),
    }
}

struct Section {
    repo: String,
    text: String,
    stat: Numstat,
}

fn is_blank(text: &str) -> bool {
    text.trim_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}')
        .is_empty()
}

/// The unified diff of two sides at the context: from the cache the hook filled when a turn stopped (two trees never change),
/// else from git, which fills it; None when git fails.
pub(crate) fn read_raw(
    git: &dyn DiffGit,
    meta: &Path,
    dir: &Path,
    (base, target): (&str, Option<&str>),
    context: u32,
) -> Option<String> {
    if let Some(text) = target.and_then(|tree| read_cached_diff(meta, base, tree, context)) {
        return Some(text);
    }
    let args = focused_diff_args(context, base, target);
    let text = git.raw(dir, &args, &[], DIFF_LIMIT)?;

    if let Some(tree) = target {
        write_cached_diff(meta, base, tree, context, &text);
    }

    Some(text)
}

/// What difftastic says changed in each file of the diff; nothing when it is not installed or fails.
pub(crate) fn facts_of(
    git: &dyn DiffGit,
    dir: &Path,
    base: &str,
    target: Option<&str>,
) -> HashMap<String, ob_diff::FileFacts> {
    if !git.difft() {
        return HashMap::default();
    }
    let mut args: Vec<String> = [
        "-c",
        "core.quotepath=off",
        "diff",
        "--ext-diff",
        "--no-textconv",
        "--submodule=short",
        "--ignore-submodules=none",
        "-M",
    ]
    .map(str::to_owned)
    .to_vec();

    args.push(base.to_owned());
    args.extend(target.map(str::to_owned));
    args.push("--".to_owned());

    git.raw(
        dir,
        &args,
        &[
            ("GIT_EXTERNAL_DIFF", "difft"),
            ("DFT_UNSTABLE", "yes"),
            ("DFT_DISPLAY", "json"),
        ],
        FACTS_LIMIT,
    )
    .map_or_default(|text| parse_output(&text))
}

/// The focused diff of one repo; the plain render when git fails, so a failure never reads as no changes.
fn focused(ctx: &Ctx<'_>, place: &Place<'_>, settings: &Settings) -> String {
    let plain = || {
        let render = Render {
            columns: ctx.columns,
            side_by_side: false,
            paths: &[],
            context: None,
            ignore_comments: false,
        };

        render_repo(ctx.git, place, ctx.tool, &render)
    };
    let context = MIN_CONTEXT.max(settings.context).max(settings.relaxed);
    let Some(raw) = read_raw(
        ctx.git,
        &ctx.env.meta(),
        place.dir,
        (place.base, place.target),
        context,
    ) else {
        return plain();
    };
    let shown = if ctx.flags.relaxed {
        settings.relaxed
    } else {
        settings.context
    };
    let options = FocusOptions {
        keep: ctx.flags.keep.clone(),
        facts: facts_of(ctx.git, place.dir, place.base, place.target),
        generated: settings.generated.clone(),
        max_whole_file_lines: None,
        context: usize::try_from(shown).ok(),
        hide_imports: ctx.flags.hide_imports,
    };
    let text = if ctx.flags.stats() {
        focused_stats(&raw, &options)
    } else {
        focused_diff(&raw, &options)
    };

    text.unwrap_or_else(|_why| plain())
}

/// The files and lines a diff changed; the full mode hides whitespace changes.
fn numstat(ctx: &Ctx<'_>, place: &Place<'_>) -> Numstat {
    let mut args: Vec<String> = ["diff", "--numstat", "-M"].map(str::to_owned).to_vec();

    if ctx.flags.full() {
        args.push("-w".to_owned());
    }
    args.push(place.base.to_owned());
    args.extend(place.target.map(str::to_owned));
    args.push("--".to_owned());

    Numstat::parse(
        &ctx.git
            .raw(place.dir, &args, &[], DIFF_LIMIT)
            .unwrap_or_default(),
    )
}

/// One repo's diff with its line counts; None when nothing changed or there is nothing to compare.
fn section(ctx: &Ctx<'_>, repo: &str) -> Option<Section> {
    let dir = ctx.env.root.join(ctx.ws).join(repo);
    let at = sides(ctx, &dir, repo)?;
    let settings = settings(ctx, &dir, repo);
    let place = Place {
        dir: &dir,
        base: &at.base,
        target: at.target.as_deref(),
    };
    let text = if ctx.flags.full() {
        let render = Render {
            columns: ctx.columns,
            side_by_side: ctx.flags.layout == Layout::SideBySide,
            paths: &[],
            context: Some(if ctx.flags.relaxed {
                settings.relaxed
            } else {
                settings.context
            }),
            ignore_comments: ctx.ignore_comments,
        };

        render_repo(ctx.git, &place, ctx.tool, &render)
    } else {
        focused(ctx, &place, &settings)
    };

    if is_blank(&text) {
        return None;
    }

    Some(Section {
        repo: repo.to_owned(),
        text,
        stat: if ctx.flags.stats() {
            Numstat::default()
        } else {
            numstat(ctx, &place)
        },
    })
}

/// `Object.keys` order of a JavaScript object: the names that are array indexes first, ascending, then the rest as written.
fn js_key_order(names: Vec<String>) -> Vec<String> {
    let index = |name: &str| {
        name.parse::<u32>()
            .ok()
            .filter(|number| *number != u32::MAX && number.to_string() == name)
    };
    let (mut numeric, rest): (Vec<String>, Vec<String>) =
        names.into_iter().partition(|name| index(name).is_some());

    numeric.sort_by_key(|name| index(name));
    numeric.extend(rest);

    numeric
}

/// The repos the workspace claims, in the order `Object.keys` lists them; None when the state file does not name the workspace.
pub(crate) fn repos_of(env: &Env, ws: &str) -> Option<Vec<String>> {
    let state: Value =
        serde_json::from_str(&std::fs::read_to_string(env.meta().join("state.json")).ok()?).ok()?;
    let repos: Vec<String> = state
        .get("workspaces")?
        .get(ws)?
        .get("repos")?
        .as_object()?
        .keys()
        .cloned()
        .collect();

    Some(js_key_order(repos))
}

/// What an empty diff says, by view.
const fn empty_message(turn: bool, start: Option<&Vec<(String, String)>>) -> &'static str {
    match (turn, start) {
        (false, _) => "no changes",
        (true, Some(_)) => "no changes in the last turn",
        (true, None) => "no turn recorded yet: send a prompt first",
    }
}

/// Print each repo's diff, or what the view holds when there is none.
fn show(
    env: &Env,
    git: &dyn DiffGit,
    (ws, flags): (&str, &Flags),
    io: &mut Io<'_>,
) -> Result<(), String> {
    let repos = repos_of(env, ws).ok_or_else(|| format!("no workspace '{ws}'"))?;
    let ctx = Ctx {
        env,
        git,
        ws,
        flags,
        layers: ob_config::load_root_layers(&env.root.join("config.yml")).ok(),
        start: read_start(&env.meta(), ws).map(|(_, trees)| trees),
        columns: git.columns(),
        tool: pick_tool(git),
        ignore_comments: ignores_comments(&env.meta(), ws),
    };
    let sections: Vec<Section> = repos
        .iter()
        .filter_map(|repo| section(&ctx, repo))
        .collect();
    let many = repos.len() > 1;
    let total = sections
        .iter()
        .fold(Numstat::default(), |sum, found| sum.plus(found.stat));
    let mut out = String::new();

    for found in &sections {
        if flags.stats() {
            if many {
                writeln!(
                    out,
                    "{BOLD}\u{2500}\u{2500} {} \u{2500}\u{2500}{RESET}",
                    found.repo
                )
                .unwrap_or_default();
            }
        } else {
            out.push_str(&header_line(
                flags,
                if many { found.stat } else { total },
                many.then_some(found.repo.as_str()),
            ));
            out.push('\n');
        }
        out.push_str(&found.text);
        out.push('\n');
    }

    if out.is_empty() {
        out.push_str(empty_message(flags.turn(), ctx.start.as_ref()));
    }

    writeln!(io.out, "{out}").map_err(|failure| failure.to_string())
}

/// What the words ask, once they are read.
fn act(
    env: &Env,
    git: &dyn DiffGit,
    overlay: &dyn Overlay,
    args: &[&str],
    io: &mut Io<'_>,
) -> Result<(), String> {
    let found = parse(args, FLAGS, VALUES).map_err(|failure| failure.0)?;
    let ws = workspace(env, found.value("ws"))?;
    let flags = flags_of(&found)?;

    if let Some(switch) = found.value("toggle") {
        return toggle(&env.meta(), &ws, switch);
    }

    if found.has("overlay") {
        return overlay.open(env, &ws);
    }

    show(env, git, (&ws, &flags), io)
}

/// Run `diff` with `args` (the words after it).
pub(crate) fn run(
    env: &Env,
    git: &dyn DiffGit,
    overlay: &dyn Overlay,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    match act(env, git, overlay, args, io) {
        Ok(()) => Exit::Code(0),
        Err(message) => {
            drop(writeln!(io.err, "overbridge: {message}"));

            Exit::Code(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// Git as a script: the diff and numstat it prints, and what it says of the default branch.
    struct Fake {
        diff: Option<&'static str>,
        numstat: &'static str,
    }

    impl DiffGit for Fake {
        fn trimmed(&self, _dir: &Path, args: &[&str]) -> Option<String> {
            match args.first().copied() {
                Some("symbolic-ref") => Some("main".to_owned()),
                Some("merge-base") => Some("abc123".to_owned()),
                _ => None,
            }
        }

        fn raw(
            &self,
            _dir: &Path,
            args: &[String],
            _env: &[(&str, &str)],
            _limit: Duration,
        ) -> Option<String> {
            if args.iter().any(|arg| arg == "--numstat") {
                return Some(self.numstat.to_owned());
            }
            self.diff.map(str::to_owned)
        }

        fn tree(&self, _dir: &Path) -> Option<String> {
            Some("c".repeat(40))
        }

        fn difft(&self) -> bool {
            false
        }
    }

    const DIFF: &str = include_str!("../tests/golden/diff-show-input.txt");

    fn world(state: &str) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path().join(".overbridge");

        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(meta.join("state.json"), state).expect("state");
        std::fs::write(
            dir.path().join("repos.toml"),
            "[repos.app]\ndefault_branch = \"main\"\n",
        )
        .expect("repos");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().join("w/app"),
            name: Some("w".to_owned()),
        };

        (dir, env)
    }

    const ONE: &str = r#"{"version":1,"workspaces":{"w":{"repos":{"app":{"branch":"b"}}}}}"#;

    /// The overlay, opened or refused.
    struct Overlays(Cell<u32>, Result<(), String>);

    impl Overlay for Overlays {
        fn show(&self, env: &Env, ws: &str) -> Result<(), String> {
            self.open(env, ws)
        }

        fn open(&self, _env: &Env, _ws: &str) -> Result<(), String> {
            self.0.set(self.0.get().saturating_add(1));

            self.1.clone()
        }
    }

    fn shown(env: &Env, git: &dyn DiffGit, args: &[&str]) -> (Exit, String) {
        over(env, git, &Overlays(Cell::new(0), Ok(())), args).0
    }

    /// Run with this overlay: the exit and what went to stdout, and what went to stderr.
    fn over(
        env: &Env,
        git: &dyn DiffGit,
        overlay: &Overlays,
        args: &[&str],
    ) -> ((Exit, String), String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };
        let exit = run(env, git, overlay, args, &mut io);

        (
            (exit, String::from_utf8(out).expect("utf8")),
            String::from_utf8(err).expect("utf8"),
        )
    }

    /// Git that cannot read the focused diff but draws the plain one.
    struct Flaky;

    impl DiffGit for Flaky {
        fn trimmed(&self, _dir: &Path, _args: &[&str]) -> Option<String> {
            None
        }

        fn raw(
            &self,
            _dir: &Path,
            args: &[String],
            _env: &[(&str, &str)],
            _limit: Duration,
        ) -> Option<String> {
            args.iter()
                .any(|arg| arg == "--color=always")
                .then(|| "PLAIN\n".to_owned())
        }

        fn tree(&self, _dir: &Path) -> Option<String> {
            None
        }

        fn difft(&self) -> bool {
            false
        }
    }

    #[test]
    fn the_branch_diff_is_what_typescript_prints() {
        let (_d, env) = world(ONE);
        let git = Fake {
            diff: Some(DIFF),
            numstat: "2\t1\tsrc/a.ts\n1\t1\tREADME.md\n",
        };

        assert_eq!(
            shown(&env, &git, &[]),
            (
                Exit::Code(0),
                include_str!("../tests/golden/diff-show-branch.txt").to_owned()
            )
        );
    }

    #[test]
    fn stats_print_the_counts_with_no_header() {
        let (_d, env) = world(ONE);
        let git = Fake {
            diff: Some(DIFF),
            numstat: "",
        };

        assert_eq!(
            shown(&env, &git, &["--stats"]),
            (
                Exit::Code(0),
                include_str!("../tests/golden/diff-show-stats.txt").to_owned()
            )
        );
    }

    #[rstest]
    #[case(false, "no changes\n")]
    #[case(true, "no turn recorded yet: send a prompt first\n")]
    fn an_empty_diff_says_why(#[case] turn: bool, #[case] want: &str) {
        let (_d, env) = world(ONE);
        let git = Fake {
            diff: Some(""),
            numstat: "",
        };

        assert_eq!(
            shown(&env, &git, if turn { &["--turn"] } else { &[] }),
            (Exit::Code(0), want.to_owned())
        );
    }

    #[test]
    fn a_turn_with_no_changes_says_so() {
        let (_d, env) = world(ONE);
        let tree = "a".repeat(40);

        std::fs::create_dir_all(env.meta().join("turn")).expect("turn");
        std::fs::write(
            env.meta().join("turn/w.json"),
            format!(r#"{{"at":1,"trees":{{"app":"{tree}"}}}}"#),
        )
        .expect("snapshot");
        let git = Fake {
            diff: Some(""),
            numstat: "",
        };

        assert_eq!(
            shown(&env, &git, &["--turn"]),
            (Exit::Code(0), "no changes in the last turn\n".to_owned())
        );
    }

    #[test]
    fn the_full_mode_prints_the_plain_diff_under_a_full_header() {
        let (_d, env) = world(ONE);
        let git = Fake {
            diff: Some(DIFF),
            numstat: "2\t1\tsrc/a.ts\n1\t1\tREADME.md\n",
        };
        let head = "\u{1b}[1mbranch \u{b7} full\u{1b}[0m \u{b7} 2 files \u{1b}[32m+3\u{1b}[0m \u{1b}[31m\u{2212}2\u{1b}[0m\u{1b}[2m  (t: turn/branch, v: focused/full, c: relaxed)\u{1b}[0m";

        for flag in ["--full", "--side-by-side"] {
            assert_eq!(
                shown(&env, &git, &[flag]),
                (Exit::Code(0), format!("{head}\n{DIFF}\n\n"))
            );
        }
    }

    #[test]
    fn a_git_that_fails_in_the_focused_mode_shows_the_plain_diff() {
        let (_d, env) = world(ONE);

        assert_eq!(
            shown(&env, &Flaky, &[]),
            (
                Exit::Code(0),
                "\u{1b}[1mbranch \u{b7} focused\u{1b}[0m \u{b7} 0 files \u{1b}[32m+0\u{1b}[0m \u{1b}[31m\u{2212}0\u{1b}[0m\u{1b}[2m  (t: turn/branch, v: focused/full, c: relaxed)\u{1b}[0m\nPLAIN\n\n\n"
                    .to_owned()
            )
        );
    }

    #[rstest]
    #[case(&["--keep", "nonsense"], "--keep: unknown noise \"nonsense\"; use format, imports, moved, comments, generated, renamed, mode, tests, repeated, docs, identifiers, threaded, modifiers, mirrors")]
    #[case(&["--keep"], "Option '--keep <value>' argument missing")]
    #[case(&["--turn=1"], "Option '--turn' does not take an argument")]
    #[case(&["--bogus"], "Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"")]
    #[case(&["--ws", "x"], "no workspace 'x'")]
    #[case(&["--focused", "--full"], "--focused conflicts with --full and --side-by-side")]
    #[case(&["--focused", "--side-by-side"], "--focused conflicts with --full and --side-by-side")]
    #[case(&["--full", "--keep", "format"], "--keep needs the focused mode (drop --full)")]
    #[case(&["--full", "--hide-imports"], "--hide-imports needs the focused mode (drop --full)")]
    #[case(&["--side-by-side", "--stats"], "--stats needs the focused mode (drop --full)")]
    #[case(&["--toggle", "nope"], "--toggle: use scope, mode or context")]
    #[case(&["--toggle"], "Option '--toggle <value>' argument missing")]
    fn a_bad_command_line_is_refused_in_typescripts_words(
        #[case] args: &[&str],
        #[case] want: &str,
    ) {
        let (_d, env) = world(ONE);
        let git = Fake {
            diff: Some(DIFF),
            numstat: "",
        };

        assert_eq!(
            over(&env, &git, &Overlays(Cell::new(0), Ok(())), args),
            (
                (Exit::Code(1), String::new()),
                format!("overbridge: {want}\n")
            )
        );
    }

    #[test]
    fn a_toggle_flips_the_saved_view_wherever_it_stands_and_shows_nothing() {
        let (_d, env) = world(ONE);
        let git = Fake {
            diff: Some(DIFF),
            numstat: "",
        };

        assert_eq!(
            shown(&env, &git, &["--turn", "--toggle", "mode"]),
            (Exit::Code(0), String::new())
        );
        assert_eq!(
            std::fs::read_to_string(env.meta().join("diff-view/w.json")).unwrap_or_default(),
            r#"{"scope":"branch","mode":"full","relaxed":false}"#
        );
    }

    #[rstest]
    #[case(Ok(()), (Exit::Code(0), ""))]
    #[case(Err("could not open the diff viewer".to_owned()), (Exit::Code(1), "overbridge: could not open the diff viewer\n"))]
    fn the_overlay_opens_instead_of_printing(
        #[case] answer: Result<(), String>,
        #[case] want: (Exit, &str),
    ) {
        let (_d, env) = world(ONE);
        let overlay = Overlays(Cell::new(0), answer);
        let ((exit, out), err) = over(&env, &Flaky, &overlay, &["--overlay"]);

        assert_eq!((exit, out, err), (want.0, String::new(), want.1.to_owned()));
        assert_eq!(overlay.0.get(), 1);
    }

    #[test]
    fn repos_list_in_object_key_order() {
        let names = ["b", "10", "a", "2", "02", "4294967295"];

        assert_eq!(
            js_key_order(names.map(str::to_owned).to_vec()),
            ["2", "10", "b", "a", "02", "4294967295"]
                .map(str::to_owned)
                .to_vec()
        );
    }

    #[test]
    fn two_repos_each_get_a_header_and_the_totals_are_per_repo() {
        let (_d, env) = world(
            r#"{"version":1,"workspaces":{"w":{"repos":{"app":{"branch":"b"},"lib":{"branch":"b"}}}}}"#,
        );
        let git = Fake {
            diff: Some(DIFF),
            numstat: "2\t1\tsrc/a.ts\n1\t1\tREADME.md\n",
        };
        let (exit, out) = shown(&env, &git, &[]);

        assert_eq!(exit, Exit::Code(0));
        assert_eq!(
            out.matches("\u{1b}[1mapp \u{b7} branch").count()
                + out.matches("\u{1b}[1mlib \u{b7} branch").count(),
            2
        );
    }

    #[rstest]
    #[case("", 0, 0, 0)]
    #[case("3\t1\ta\n-\t-\tb.png\nnot a row\n", 2, 3, 1)]
    fn numstat_totals_skip_binary_counts(
        #[case] text: &str,
        #[case] files: u64,
        #[case] added: u64,
        #[case] deleted: u64,
    ) {
        let stat = Numstat::parse(text);

        assert_eq!(
            (stat.files, stat.added, stat.deleted),
            (files, added, deleted)
        );
    }
}
