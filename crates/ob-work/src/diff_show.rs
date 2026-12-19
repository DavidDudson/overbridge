//! `overbridge diff [--turn] [--relaxed] [--keep kinds] [--hide-imports] [--stats]`: each claimed repo's focused diff, printed once,
//! as `diff` of `src/panes.ts` does. The branch scope compares the worktree with the merge base of HEAD and the default branch;
//! the turn scope compares the tree recorded when the last prompt began with the tree now.
//!
//! The full mode (`--full`, `--side-by-side`), the overlay, `--ws`, an owner layer in the root config and anything this does not
//! read stay with TypeScript, and so does any failure of git: nothing is printed until every repo is read.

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

/// A case TypeScript must judge.
#[derive(Debug, Clone, Copy)]
struct LeftToTypeScript;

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

#[derive(Debug, Default)]
struct Flags {
    scope: Scope,
    output: Output,
    relaxed: bool,
    hide_imports: bool,
    keep: HashSet<Noise>,
}

impl Flags {
    fn turn(&self) -> bool {
        self.scope == Scope::Turn
    }

    fn stats(&self) -> bool {
        self.output == Output::Stats
    }
}

/// The noise kinds of a `--keep` list; None for a name that is not one.
fn noises(list: &str) -> Option<HashSet<Noise>> {
    list.split(',')
        .filter(|name| !name.is_empty())
        .map(|name| Noise::ALL.into_iter().find(|noise| noise.as_str() == name))
        .collect()
}

/// The focused mode's flags; None for any word this does not read.
fn parse_flags(args: &[&str]) -> Option<Flags> {
    let mut flags = Flags::default();
    let mut words = args.iter();

    while let Some(word) = words.next() {
        match *word {
            "--turn" => flags.scope = Scope::Turn,
            "--relaxed" => flags.relaxed = true,
            "--hide-imports" => flags.hide_imports = true,
            "--stats" => flags.output = Output::Stats,
            // the default mode, and a flag older layouts still pass
            "--focused" | "--follow" => {}
            "--keep" => flags.keep = noises(words.next()?)?,
            other => flags.keep = noises(other.strip_prefix("--keep=")?)?,
        }
    }

    Some(flags)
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
    let relaxed = if flags.relaxed { " \u{b7} relaxed" } else { "" };
    let name = repo.map_or_else(String::new, |name| format!("{name} \u{b7} "));

    format!(
        "{BOLD}{name}{scope} \u{b7} focused{relaxed}{RESET} \u{b7} {}{DIM}  (t: turn/branch, v: focused/full, c: relaxed){RESET}",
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
}

/// The repo's diff settings under the root layers; None when TypeScript must judge.
fn settings(ctx: &Ctx<'_>, dir: &Path, repo: &str) -> Option<Settings> {
    settings_in(ctx.layers.as_ref(), dir, repo)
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

/// One repo's focused diff with its line counts; Ok(None) when nothing changed or there is nothing to compare.
fn section(ctx: &Ctx<'_>, repo: &str) -> Result<Option<Section>, LeftToTypeScript> {
    let dir = ctx.env.root.join(ctx.ws).join(repo);
    let Some(at) = sides(ctx, &dir, repo) else {
        return Ok(None);
    };
    let settings = settings(ctx, &dir, repo).ok_or(LeftToTypeScript)?;
    let context = MIN_CONTEXT.max(settings.context).max(settings.relaxed);
    let meta = ctx.env.meta();
    let target = at.target.as_deref();
    let raw =
        read_raw(ctx.git, &meta, &dir, (&at.base, target), context).ok_or(LeftToTypeScript)?;
    let shown = if ctx.flags.relaxed {
        settings.relaxed
    } else {
        settings.context
    };
    let facts = facts_of(ctx.git, &dir, &at.base, target);
    let options = FocusOptions {
        keep: ctx.flags.keep.clone(),
        facts,
        generated: settings.generated,
        max_whole_file_lines: None,
        context: Some(usize::try_from(shown).map_err(|_why| LeftToTypeScript)?),
        hide_imports: ctx.flags.hide_imports,
    };
    let text = if ctx.flags.stats() {
        focused_stats(&raw, &options)
    } else {
        focused_diff(&raw, &options)
    }
    .map_err(|_why| LeftToTypeScript)?;

    if is_blank(&text) {
        return Ok(None);
    }
    let stat = if ctx.flags.stats() {
        Numstat::default()
    } else {
        let mut args: Vec<String> = ["diff", "--numstat", "-M"].map(str::to_owned).to_vec();

        args.push(at.base);
        args.extend(at.target);
        args.push("--".to_owned());

        Numstat::parse(
            &ctx.git
                .raw(&dir, &args, &[], DIFF_LIMIT)
                .ok_or(LeftToTypeScript)?,
        )
    };

    Ok(Some(Section {
        repo: repo.to_owned(),
        text,
        stat,
    }))
}

/// The repos the workspace claims, in the order its state file lists them; None when TypeScript must judge.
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

    // JavaScript lists whole-number keys first, in number order
    repos
        .iter()
        .all(|name| name.bytes().any(|byte| !byte.is_ascii_digit()))
        .then_some(repos)
}

/// What an empty diff says, by view.
const fn empty_message(turn: bool, start: Option<&Vec<(String, String)>>) -> &'static str {
    match (turn, start) {
        (false, _) => "no changes",
        (true, Some(_)) => "no changes in the last turn",
        (true, None) => "no turn recorded yet: send a prompt first",
    }
}

/// Run `diff` with `args` (the words after it).
pub(crate) fn run(env: &Env, git: &dyn DiffGit, args: &[&str], io: &mut Io<'_>) -> Exit {
    let (Some(flags), Some(ws)) = (parse_flags(args), env.name.as_deref()) else {
        return Exit::Fallback;
    };

    if ws.is_empty() || ws.contains('/') {
        return Exit::Fallback;
    }
    let Some(repos) = repos_of(env, ws) else {
        return Exit::Fallback;
    };
    let Ok(layers) = root_layers(env) else {
        return Exit::Fallback;
    };
    let ctx = Ctx {
        env,
        git,
        ws,
        flags: &flags,
        layers,
        start: read_start(&env.meta(), ws).map(|(_, trees)| trees),
    };
    let mut sections = Vec::new();

    for repo in &repos {
        match section(&ctx, repo) {
            Ok(found) => sections.extend(found),
            Err(LeftToTypeScript) => return Exit::Fallback,
        }
    }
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
                &flags,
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

    match writeln!(io.out, "{out}") {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

#[cfg(test)]
mod tests {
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

    fn shown(env: &Env, git: &Fake, args: &[&str]) -> (Exit, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };
        let exit = run(env, git, args, &mut io);

        (exit, String::from_utf8(out).expect("utf8"))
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

    #[rstest]
    #[case(&["--full"])]
    #[case(&["--side-by-side"])]
    #[case(&["--overlay"])]
    #[case(&["--ws", "x"])]
    #[case(&["pane"])]
    #[case(&["--keep", "nonsense"])]
    #[case(&["--keep"])]
    #[case(&["--turn=1"])]
    fn anything_else_is_typescripts(#[case] args: &[&str]) {
        let (_d, env) = world(ONE);
        let git = Fake {
            diff: Some(DIFF),
            numstat: "",
        };

        assert_eq!(shown(&env, &git, args), (Exit::Fallback, String::new()));
    }

    #[test]
    fn git_failing_leaves_the_whole_command_to_typescript() {
        let (_d, env) = world(ONE);
        let git = Fake {
            diff: None,
            numstat: "",
        };

        assert_eq!(shown(&env, &git, &[]), (Exit::Fallback, String::new()));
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
