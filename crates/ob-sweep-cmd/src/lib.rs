//! `overbridge top sweep`: the merged-PR sweep (`sweepMerged` of `src/merge-sweep.ts`).
//!
//! Refreshes the stale caches of the single-claim workspaces that have a PR (the way `top refresh` does, a few at a time), decides
//! each workspace with `ob_sweep::sweep_merged` over the facts read here (state, caches, agent files, proposals and git), marks the
//! ones held back by unsaved work under the state lock, and then hands the two side effects that stay in TypeScript to its CLI:
//! thawing the workspaces whose blocker merged (`top resolve-blocked`) and starting each removal (`rm --begin`, which marks the
//! workspace removing, starts the worker and closes the tab). A read that fails keeps its workspace and is logged.

use std::collections::BTreeSet;
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use ob_fs::{LockPolicy, SystemPace};
use ob_git::GitRead as _;
use ob_proto::state::{CleanupCause, State};
use ob_sweep::reads::{claimed_cache, open_proposals, read_json, top_cache_path, turn_edits};
use ob_sweep::{
    AgentFacts, AgentSource, PortError, Refresh, SweepFacts, record_blocks, stale_candidates,
    sweep_merged,
};
use ob_ws::{agent_record, at_rest};

use ob_cli::prlist_refresh::{CommandGh, Gh};
use ob_cli::refresh::Exit;
use ob_cli::top_refresh;
use ob_cli::{Env, Git};

/// How many caches refresh at once.
const REFRESH_AT_ONCE: usize = 4;

/// How long the TypeScript side of one removal or of the blocked pass may take.
const TS_LIMIT: Duration = Duration::from_secs(120);

/// `overbridge top sweep`.
pub fn run(env: &Env, _git: &dyn Git, args: &[&str], log: &mut dyn FnMut(&str)) -> Exit {
    run_with(env, args, &CommandGh, log)
}

/// `run` over an injected `gh`, which also runs the TypeScript CLI.
pub fn run_with(env: &Env, args: &[&str], gh: &dyn Gh, log: &mut dyn FnMut(&str)) -> Exit {
    if !args.is_empty() {
        log("usage: overbridge top sweep");

        return Exit::Code(1);
    }
    let Some(state) = read_state(env) else {
        log("top sweep: the state file cannot be read");

        return Exit::Code(1);
    };

    sweep(env, &state, gh, log)
}

fn read_state(env: &Env) -> Option<State> {
    serde_json::from_str(&std::fs::read_to_string(env.meta().join("state.json")).ok()?).ok()
}

/// Whether a process with this pid exists (one we may not signal still counts).
fn pid_alive(pid: u32) -> bool {
    use rustix::io::Errno;
    use rustix::process::{Pid, test_kill_process};

    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return false;
    };

    match test_kill_process(pid) {
        Ok(()) => true,
        Err(err) => err == Errno::PERM,
    }
}

fn alive(pid: u64) -> bool {
    u32::try_from(pid).is_ok_and(pid_alive)
}

/// What the sweep reads of the world.
struct Facts<'a> {
    env: &'a Env,
    state: &'a State,
    now: u64,
    git: ob_git::Git,
}

impl Facts<'_> {
    fn worktree(&self, ws: &str, repo: &str) -> PathBuf {
        self.env.root.join(ws).join(repo)
    }

    fn workspace(&self, ws: &str) -> Result<&ob_proto::state::Workspace, PortError> {
        self.state
            .workspaces
            .get(ws)
            .ok_or_else(|| PortError::new(format!("no workspace '{ws}'")))
    }

    /// Nothing uncommitted, no stash and no unpushed commit in any claimed repo (`gitClean`).
    fn git_clean(&self, ws: &str) -> Result<bool, PortError> {
        Ok(self.workspace(ws)?.repos.iter().all(|(repo, claim)| {
            let wt = self.worktree(ws, repo);

            !self.git.is_dirty(&wt)
                && !self.git.has_unpushed(&wt)
                && !self.git.has_stash(&wt, &[claim.branch.as_deref()])
        }))
    }

    /// Nothing uncommitted or stashed, and each repo's HEAD within its merged PR's head (`mergedClean`).
    fn merged_clean(
        &self,
        ws: &str,
        heads: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<bool, PortError> {
        Ok(self.workspace(ws)?.repos.iter().all(|(repo, claim)| {
            let wt = self.worktree(ws, repo);

            if !wt.exists() {
                return true;
            }
            if self.git.is_dirty(&wt) || self.git.has_stash(&wt, &[claim.branch.as_deref()]) {
                return false;
            }

            match heads.get(repo).and_then(serde_json::Value::as_str) {
                None => !self.git.has_unpushed(&wt),
                Some(head) => self.git.contained_in_pr_head(&wt, head),
            }
        }))
    }
}

impl AgentSource for Facts<'_> {
    fn agent(&self, ws: &str) -> Result<AgentFacts, PortError> {
        let meta = self.env.meta();
        let now = f64::from(u32::try_from(self.now / 1000).unwrap_or(u32::MAX)) * 1000.0;
        let mid_turn = agent_record(&meta, ws, now, &pid_alive)
            .is_some_and(|(state, agents)| !at_rest(Some(&state)) || agents > 0);
        let edited = turn_edits(&meta, ws).is_some_and(|edits| edits > 0.0);

        Ok(AgentFacts {
            working: mid_turn && edited,
        })
    }
}

impl SweepFacts for Facts<'_> {
    fn cache_at(&self, ws: &str) -> Result<Option<u64>, PortError> {
        Ok(read_json(&top_cache_path(&self.env.meta(), ws))
            .and_then(|cache| cache.get("at").and_then(serde_json::Value::as_u64)))
    }

    fn merged(&self, ws: &str) -> Result<bool, PortError> {
        claimed_cache(&self.env.meta(), self.state, ws)
            .map(|cache| cache.merged.is_some())
            .map_err(PortError::new)
    }

    fn clean(&self, ws: &str) -> Result<bool, PortError> {
        let cache = claimed_cache(&self.env.meta(), self.state, ws).map_err(PortError::new)?;

        match &cache.merged {
            Some(heads) => self.merged_clean(ws, heads),
            None => self.git_clean(ws),
        }
    }

    fn rm_ok(&self, ws: &str) -> Result<bool, PortError> {
        let workspace = self.workspace(ws)?;

        if workspace.admin.is_some() || workspace.review.is_some() || workspace.removing.is_some() {
            return Ok(false);
        }
        let Some(mark) = &workspace.cleanup else {
            return Ok(false);
        };
        // the mark is live while each repo it names is still at that head with no PR
        let live = !mark.heads.is_empty()
            && mark.heads.iter().all(|(repo, sha)| {
                let wt = self.worktree(ws, repo);

                self.git.head_sha(&wt).as_deref() == Some(sha.as_str())
                    && workspace
                        .repos
                        .get(repo)
                        .is_some_and(|claim| claim.pr.is_none())
            });
        let unsaved = workspace.repos.keys().any(|repo| {
            let wt = self.worktree(ws, repo);

            wt.exists() && (self.git.is_dirty(&wt) || self.git.has_unpushed(&wt))
        });

        Ok(live && !unsaved && open_proposals(&self.env.meta(), ws) == 0)
    }

    fn open_proposals(&self, ws: &str) -> Result<u64, PortError> {
        Ok(u64::try_from(open_proposals(&self.env.meta(), ws)).unwrap_or(u64::MAX))
    }
}

/// Refreshes a cache the way `top refresh` does, once per workspace.
struct Refresher<'a> {
    env: &'a Env,
    gh: &'a dyn Gh,
    done: &'a BTreeSet<String>,
    lines: Vec<String>,
}

impl Refresh for Refresher<'_> {
    fn refresh(&mut self, ws: &str) {
        if self.done.contains(ws) {
            return;
        }
        refresh_one(self.env, self.gh, ws, &mut self.lines);
    }
}

fn refresh_one(env: &Env, gh: &dyn Gh, ws: &str, lines: &mut Vec<String>) {
    top_refresh::run_with(env, &["--ws", ws], gh, &mut |line| {
        lines.push(line.to_owned());
    });
}

/// Refresh `stale` a few at a time; the log lines come back in the order of `stale`.
fn refresh_all(env: &Env, gh: &dyn Gh, stale: &[String]) -> Vec<String> {
    let lines = Mutex::new(vec![Vec::new(); stale.len()]);

    for chunk in stale.chunks(REFRESH_AT_ONCE) {
        std::thread::scope(|scope| {
            for ws in chunk {
                let slot = stale.iter().position(|name| name == ws).unwrap_or_default();
                let lines = &lines;

                scope.spawn(move || {
                    let mut mine = Vec::new();

                    refresh_one(env, gh, ws, &mut mine);
                    if let Ok(mut all) = lines.lock() {
                        all[slot] = mine;
                    }
                });
            }
        });
    }

    lines
        .into_inner()
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .collect()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

/// The TypeScript CLI: `OVERBRIDGE_TS` (an empty value counts as unset), else `overbridge`.
fn ts_cli() -> String {
    std::env::var("OVERBRIDGE_TS")
        .ok()
        .filter(|program| !program.is_empty())
        .unwrap_or_else(|| "overbridge".to_owned())
}

/// Run the TypeScript CLI with `args`; its last stderr line when it failed.
fn ts(gh: &dyn Gh, args: &[&str]) -> Result<(), String> {
    let mut cmd = vec![ts_cli()];

    cmd.extend(args.iter().map(|arg| (*arg).to_owned()));
    let Some(done) = gh.run(&cmd, TS_LIMIT) else {
        return Err("the TypeScript CLI could not run".to_owned());
    };

    if done.ok {
        return Ok(());
    }

    Err(done
        .stderr
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map_or_else(|| "the TypeScript CLI failed".to_owned(), str::to_owned))
}

fn sweep(env: &Env, state: &State, gh: &dyn Gh, log: &mut dyn FnMut(&str)) -> Exit {
    let now = now_ms();
    let facts = Facts {
        env,
        state,
        now,
        git: ob_git::Git::default(),
    };
    let stale = stale_candidates(state, now, &alive, |ws| facts.cache_at(ws).ok().flatten());

    refresh_all(env, gh, &stale)
        .iter()
        .for_each(|line| log(line));
    let done: BTreeSet<String> = stale.into_iter().collect();
    let mut refresher = Refresher {
        env,
        gh,
        done: &done,
        lines: Vec::new(),
    };
    let outcome = sweep_merged(state, now, &alive, &facts, &mut refresher);

    refresher.lines.iter().for_each(|line| log(line));
    outcome.faults.iter().for_each(|line| log(line));

    if let Err(why) = mark_blocked(env, &outcome.verdicts) {
        log(&format!(
            "top sweep: the unsaved-work marks were not written: {why}"
        ));
    }
    if let Err(why) = ts(gh, &["top", "resolve-blocked"]) {
        log(&format!(
            "top sweep: blocked workspaces were not resolved: {why}"
        ));
    }

    for removal in &outcome.removals {
        let why = if removal.cause == CleanupCause::Cleanup {
            "marked ready for cleanup"
        } else {
            "every PR has merged"
        };

        match ts(
            gh,
            &[
                "rm",
                &removal.ws,
                "--begin",
                "--cause",
                removal.cause.as_str(),
                "--landing",
                "if-focused",
            ],
        ) {
            Ok(()) => log(&format!("removing {}: {why}", removal.ws)),
            Err(refusal) => log(&refusal),
        }
    }

    Exit::Code(0)
}

/// Write each workspace's "merged · unsaved work" mark, touching the state file only when a mark changes.
fn mark_blocked(
    env: &Env,
    verdicts: &std::collections::BTreeMap<String, ob_sweep::Verdict>,
) -> Result<(), String> {
    let meta = env.meta();

    ob_fs::update_json(
        &meta.join("state.json"),
        (&meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        || serde_json::json!({ "version": 1, "workspaces": {} }),
        |value: &mut serde_json::Value| -> Result<(), Infallible> {
            if let Ok(mut state) = serde_json::from_value::<State>(value.clone())
                && record_blocks(&mut state, verdicts)
                && let Ok(next) = serde_json::to_value(&state)
            {
                *value = next;
            }

            Ok(())
        },
    )
    .map_err(|err| err.to_string())
}
