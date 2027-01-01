//! `overbridge cleanup [--json] [--no-fetch]`: reports what each workspace and orphan folder is fit for.
//!
//! Report only; `overbridge rm` removes. Pure verdicts are in `cleanup_scan`, reads in `cleanup_gather`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_cli::Env;
use ob_git::RepoSpec;
use ob_termtext::{cell as padded, text_width};
use serde_json::Value;

use crate::Ctx;
use crate::add::read_repos;
use crate::args::parse;
use crate::cleanup_gather::{Claim, LocalDeps, RemoteDeps, Target, TargetRepo, gather_facts};
use crate::cleanup_rounds::{
    Exec, Facts, Limits, Processes, ReadError, load_facts, save_facts, scan_in_rounds,
};
use crate::cleanup_scan::{Finding, classify, explain};
use crate::cleanup_tracker::Tracker;
use crate::config::LifeSection;
use crate::failure::Failure;
use crate::layout::ORCHESTRATION;
use crate::next::count_proposals;
use crate::order::{is_removing, pid_alive};

const USAGE: &str = "usage: overbridge cleanup [--json] [--no-fetch] [--explain <workspace>]";

/// What overbridge and the OS put in a workspace folder beside the worktrees.
const GENERATED: [&str; 8] = [
    ".claude",
    ".overbridge",
    "CLAUDE.md",
    ".agents",
    "AGENTS.md",
    ".overbridge-plans",
    "plans",
    ".DS_Store",
];

fn is_orchestration(name: &str) -> bool {
    ORCHESTRATION.contains(&name)
}

/// A workspace name: a letter or digit, then letters, digits, `.`, `_` and `-`.
pub(crate) fn is_name(name: &str) -> bool {
    let mut letters = name.chars();

    letters
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && letters.all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '.' | '_' | '-'))
}

fn natural(left: &str, right: &str) -> std::cmp::Ordering {
    ob_cli::natural::compare(left, right)
}

fn real(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path).unwrap_or(path)
}

/// The registered worktrees of every repo that sit inside `name`'s folder.
pub(crate) fn worktrees_in(
    root: &Path,
    specs: &[RepoSpec],
    name: &str,
    limit: Duration,
) -> Vec<(String, PathBuf)> {
    let dir = root.join(name);

    specs
        .iter()
        .flat_map(|spec| {
            ob_git::registered_worktrees(root, &spec.name, limit)
                .into_iter()
                .map(real)
                .filter(|path| path.starts_with(&dir) && *path != dir)
                .map(|path| (spec.name.clone(), path))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// A folder under the root, unlisted in state, that was a workspace: it holds a registered worktree or a generated `.claude` or `.agents`
/// folder. Any other folder is not overbridge's.
pub(crate) fn is_orphan(
    root: &Path,
    specs: &[RepoSpec],
    name: &str,
    listed: &serde_json::Map<String, Value>,
    limit: Duration,
) -> bool {
    let dir = root.join(name);

    if !is_name(name) || is_orchestration(name) || listed.contains_key(name) || !dir.is_dir() {
        return false;
    }

    dir.join(".claude").is_dir()
        || dir.join(".agents").is_dir()
        || !worktrees_in(root, specs, name, limit).is_empty()
}

/// Every workspace in state that is not an orchestration tab, being removed or an admin workspace, then every orphan folder.
fn targets(
    root: &Path,
    specs: &[RepoSpec],
    state: &Value,
    now_ms: u64,
    limit: Duration,
) -> Vec<Target> {
    let empty = serde_json::Map::new();
    let listed = crate::state::workspaces_in(state).map_or(&empty, |all| all.fields());
    let mut names: Vec<&String> = listed.keys().collect();
    names.sort_by(|left, right| natural(left, right));
    let mut found: Vec<Target> = names
        .into_iter()
        .filter_map(|ws| {
            let record = listed.get(ws)?.as_object()?;

            if is_orchestration(ws) || is_removing(record, now_ms) || record.contains_key("admin") {
                return None;
            }
            let repos = record
                .get("repos")
                .and_then(Value::as_object)
                .map_or_default(|claims| {
                    claims
                        .iter()
                        .map(|(repo, claim)| TargetRepo {
                            repo: repo.clone(),
                            wt: root.join(ws).join(repo),
                            claim: Claim {
                                branch: claim
                                    .get("branch")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned),
                                pr: claim.get("pr").and_then(Value::as_u64),
                            },
                        })
                        .collect()
                });

            Some(Target {
                ws: ws.clone(),
                orphan: false,
                repos,
                mark: record.get("cleanup").cloned(),
                marked: record.get("markedForRemoval").cloned(),
                topic: record
                    .get("topic")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect();
    let mut orphans: Vec<String> = std::fs::read_dir(root).map_or_default(|entries| {
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.') && is_orphan(root, specs, name, listed, limit))
            .collect()
    });
    orphans.sort_by(|left, right| natural(left, right));
    found.extend(orphans.into_iter().map(|ws| {
        Target {
            repos: worktrees_in(root, specs, &ws, limit)
                .into_iter()
                .map(|(repo, wt)| TargetRepo {
                    repo,
                    wt,
                    claim: Claim::default(),
                })
                .collect(),
            ws,
            orphan: true,
            mark: None,
            marked: None,
            topic: None,
        }
    }));

    found
}

/// Workspace folder entries that are neither a `worktrees` folder name nor generated.
///
/// A missing folder lists nothing. An unreadable folder or entry is an error: it must never read as having no stray files.
pub(crate) fn stray_files(dir: &Path, worktrees: &[String]) -> Result<Vec<String>, ReadError> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let unread =
        |fault: std::io::Error| ReadError::new(format!("cannot read {}: {fault}", dir.display()));
    let mut found: Vec<String> = Vec::new();

    for entry in std::fs::read_dir(dir).map_err(unread)? {
        let name = entry
            .map_err(unread)?
            .file_name()
            .to_string_lossy()
            .into_owned();

        if !worktrees.contains(&name) && !GENERATED.contains(&name.as_str()) {
            found.push(name);
        }
    }
    found.sort_by(|left, right| natural(left, right));

    Ok(found)
}

/// Milliseconds as the float the agent-state reader takes; an unrepresentable one reads as far in the future.
fn millis(ms: u64) -> f64 {
    ms.to_string().parse().unwrap_or(f64::MAX)
}

/// The reads of a real scan, through the pass's `exec`.
struct Reads<'run> {
    env: &'run Env,
    trackers: &'run [ob_tickets::StatusProvider],
    exec: &'run dyn Exec,
    specs: &'run [RepoSpec],
    now_ms: u64,
    refs: RefCell<HashMap<String, Result<String, ReadError>>>,
    limits: Limits,
}

impl RemoteDeps for Reads<'_> {
    fn exec(&self) -> &dyn Exec {
        self.exec
    }

    fn tracker(&self, _repo: &str, wt: &Path) -> Option<Tracker> {
        let config = ob_config_run::config_get::resolve(
            self.env,
            &ob_cli::GitCli,
            Some(&wt.to_string_lossy()),
        )?;

        Tracker::from_config(&config, wt, self.trackers)
    }

    fn default_ref(&self, repo: &str) -> Result<String, ReadError> {
        self.refs
            .borrow_mut()
            .entry(repo.to_owned())
            .or_insert_with(|| {
                let spec = self
                    .specs
                    .iter()
                    .find(|spec| spec.name == repo)
                    .ok_or_else(|| {
                        ReadError::new(format!(
                            "unknown repo '{repo}'. Register it with `overbridge repo add {repo} <url>`"
                        ))
                    })?;

                ob_git::default_branch(&self.env.root, spec, self.limits.git)
                    .map(|branch| format!("origin/{branch}"))
                    .map_err(|fault| ReadError::new(fault.to_string()))
            })
            .clone()
    }

    fn leftover_commits(&self, wt: &Path, pr_head: &str) -> Option<Vec<String>> {
        ob_git::CliGit::with_timeout(self.limits.git)
            .fetch_within(self.limits.git)
            .leftover_commits(wt, pr_head)
    }

    fn pr_search_limit(&self) -> usize {
        self.limits.pr_search_limit
    }

    fn stack_layers(&self, repo: &str, branch: Option<&str>) -> Vec<(String, Option<u64>)> {
        ob_stacks::local_stacks(&self.env.root, repo)
            .ok()
            .and_then(|stacks| {
                ob_stacks::containing(&stacks, branch.unwrap_or_default())
                    .filter(|stack| stack.layers.len() > 1)
                    .map(|stack| {
                        stack
                            .layers
                            .iter()
                            .map(|layer| (layer.branch.clone(), layer.pr))
                            .collect()
                    })
            })
            .unwrap_or_default()
    }
}

impl LocalDeps for Reads<'_> {
    fn agent(&self, ws: &str) -> Option<String> {
        ob_ws::agent_state(&self.env.meta(), ws, millis(self.now_ms), &|pid| {
            pid_alive(u64::from(pid))
        })
    }

    fn stray_files(&self, ws: &str, repos: &[String]) -> Result<Vec<String>, ReadError> {
        stray_files(&self.env.root.join(ws), repos)
    }

    fn open_proposals(&self, ws: &str) -> usize {
        count_proposals(&self.env.meta(), ws, &["pending", "changed"])
    }
}

/// One finding per workspace and orphan. Each is read on its own, so one bad workspace never hides the rest.
fn scan(reads: &Reads<'_>, found: &[Target]) -> Vec<Finding> {
    found
        .iter()
        .map(|target| match gather_facts(target, reads) {
            Ok(facts) => classify(&facts),
            Err(why) => Finding::unreadable(&target.ws, target.orphan, &why.why),
        })
        .collect()
}

/// The words one table row is cut into, each padded to its column and the row's end trimmed.
fn table(header: &[&str], rows: &[Vec<String>]) -> String {
    let width = |column: usize| {
        std::iter::once(header.get(column).copied().unwrap_or_default())
            .chain(
                rows.iter()
                    .map(|row| row.get(column).map_or("", String::as_str)),
            )
            .map(text_width)
            .max()
            .unwrap_or(0)
    };
    let widths: Vec<usize> = (0..header.len()).map(width).collect();
    let line = |cells: Vec<&str>| {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(cell, wide)| padded(cell, *wide))
            .collect();

        format!("{}\n", padded.join("  ").trim_end())
    };
    let mut out = line(header.to_vec());

    for row in rows {
        out.push_str(&line(row.iter().map(String::as_str).collect()));
    }

    out
}

fn report(findings: &[Finding]) -> String {
    let rows: Vec<Vec<String>> = findings
        .iter()
        .map(|found| {
            let mut kinds: Vec<&str> = Vec::new();

            for blocker in &found.blockers {
                if !kinds.contains(&blocker.kind.word()) {
                    kinds.push(blocker.kind.word());
                }
            }

            vec![
                if found.facts.orphan {
                    format!("{} (orphan)", found.facts.ws)
                } else {
                    found.facts.ws.clone()
                },
                found.verdict.word().to_owned(),
                found.reason.word().to_owned(),
                kinds.join(","),
                found.summary.clone(),
            ]
        })
        .collect();

    table(&["ws", "verdict", "reason", "blockers", ""], &rows)
}

fn log(ctx: &mut Ctx<'_>, text: &str) {
    drop(writeln!(ctx.err, "{text}"));
}

/// Fetch every registered repo that is cloned; a failed fetch is logged and the refs on disk are used.
fn fetch_all(ctx: &mut Ctx<'_>, specs: &[RepoSpec], limit: Duration) {
    for spec in specs {
        if !ob_git::bare_path(&ctx.env.root, &spec.name).exists() {
            continue;
        }

        if let Err(fault) = ob_git::fetch(&ctx.env.root, spec, limit, &mut |_line| {}) {
            log(
                ctx,
                &format!(
                    "{}: fetch failed, using the refs on disk: {fault}",
                    spec.name
                ),
            );
        }
    }
}

/// The scan's limits: the root `config.yml`'s `cleanup` block over the defaults; a root config that does not load gives the defaults.
pub(crate) fn root_limits(root: &Path) -> Limits {
    let top = ob_config::read_root_text(&root.join("config.yml"))
        .ok()
        .and_then(|text| ob_cli::parse_yaml(&text, "config.yml").ok());

    top.and_then(|found| LifeSection::from_config(&found).ok())
        .map_or_else(Limits::default, |section| {
            Limits::from_section(&section.cleanup)
        })
}

/// `overbridge cleanup`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["explain"], &["json", "no-fetch", "dry-run"])?;

    if !parsed.positionals.is_empty() {
        return Err(Failure::say(USAGE));
    }
    let specs = read_repos(&ctx.env.root)?;
    let limits = root_limits(&ctx.env.root);

    if !parsed.flag("no-fetch") {
        fetch_all(ctx, &specs, limits.git);
    }
    let state: Value = ob_fs::read_json(&ctx.env.meta().join("state.json"))
        .map_err(|fault| Failure::say(fault.to_string()))?
        .unwrap_or_else(|| serde_json::json!({"workspaces": {}}));
    let found = targets(&ctx.env.root, &specs, &state, ctx.now_ms, limits.git);
    let explain_ws = parsed.value("explain").map(str::to_owned);
    let found: Vec<_> = match &explain_ws {
        Some(name) => found
            .into_iter()
            .filter(|target| target.ws == *name)
            .collect(),
        None => found,
    };

    if let (Some(name), true) = (&explain_ws, found.is_empty()) {
        return Err(Failure::say(format!("no workspace '{name}'")));
    }
    let file = ctx.env.meta().join("cleanup-facts.json");
    let store = RefCell::new(load_facts(&file));
    let path = (ctx.var)("PATH");
    let runner = Processes { path, limits };
    let facts = Facts {
        store: &store,
        now: ctx.now_ms,
        ttl: limits.fact_ttl_ms,
        limits,
    };
    let rounds = scan_in_rounds(&runner, &facts, |exec| {
        let reads = Reads {
            env: ctx.env,
            trackers: ctx.trackers,
            exec,
            specs: &specs,
            now_ms: ctx.now_ms,
            refs: RefCell::new(HashMap::new()),
            limits,
        };

        scan(&reads, &found)
    });

    if let Err(why) = save_facts(&store.borrow(), ctx.now_ms, &file, &limits) {
        log(ctx, &format!("could not save {}: {why}", file.display()));
    }
    let findings = rounds.result;
    log(
        ctx,
        &format!(
            "cleanup: {} findings, {} reads over {} passes",
            findings.len(),
            rounds.fetched,
            rounds.passes
        ),
    );

    if rounds.unanswered > 0 {
        log(
            ctx,
            &format!(
                "cleanup: stopped after {} passes with {} reads unanswered. Their workspaces are kept",
                rounds.passes, rounds.unanswered
            ),
        );
    }

    if explain_ws.is_some() {
        for found in &findings {
            drop(write!(ctx.out, "{}", explain(found)));

            for problem in &found.facts.problems {
                log(ctx, &format!("{}: {problem}", found.facts.ws));
            }
        }

        return Ok(());
    }

    if parsed.flag("json") {
        let all = Value::Array(findings.iter().map(Finding::to_json).collect());
        let text =
            serde_json::to_string_pretty(&all).map_err(|fault| Failure::say(fault.to_string()))?;
        drop(writeln!(ctx.out, "{text}"));

        return Ok(());
    }
    drop(write!(ctx.out, "{}", report(&findings)));

    for found in &findings {
        for problem in &found.facts.problems {
            log(ctx, &format!("{}: {problem}", found.facts.ws));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_table_pads_every_column_but_trims_the_row() {
        let rows = vec![vec!["w1".to_owned(), "keep".to_owned(), "x".to_owned()]];

        assert_eq!(
            table(&["ws", "verdict", ""], &rows),
            "ws  verdict\nw1  keep     x\n"
        );
    }

    #[test]
    fn a_name_starts_with_a_letter_or_digit() {
        assert_eq!(
            ["w1", "a.b_c-d", "-x", ".git", "", "a b"].map(is_name),
            [true, true, false, false, false, false]
        );
    }

    #[test]
    fn stray_files_skip_worktrees_and_what_overbridge_writes() {
        let dir = tempfile::tempdir().expect("tmp");

        for name in [
            "app",
            ".claude",
            ".overbridge",
            "CLAUDE.md",
            "notes.txt",
            "b.txt",
            ".DS_Store",
        ] {
            std::fs::write(dir.path().join(name), "").expect("file");
        }

        assert_eq!(
            stray_files(dir.path(), &["app".to_owned()]),
            Ok(vec!["b.txt".to_owned(), "notes.txt".to_owned()])
        );
    }

    #[test]
    fn a_missing_folder_has_no_strays() {
        let dir = tempfile::tempdir().expect("tmp");

        assert_eq!(stray_files(&dir.path().join("gone"), &[]), Ok(Vec::new()));
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_folder_is_an_error_not_an_empty_list() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("tmp");
        let locked = dir.path().join("w1");

        std::fs::create_dir_all(&locked).expect("dir");
        std::fs::write(locked.join("notes.txt"), "").expect("file");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        let root = std::fs::read_dir(&locked).is_ok();
        let got = stray_files(&locked, &[]);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        // root reads any folder, so there is nothing to refuse
        if root {
            return;
        }
        assert!(got.expect_err("unreadable").why.starts_with("cannot read "));
    }
}
