//! The top pane's host on this machine: the snapshot reader, the timer's view of the multiplexer, the press queue, the cache rebuild and the
//! children that carry out a press. Every child is an `ob` command, which forwards to the daemon when one hosts the action.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ob_cli::Env;
use ob_mux::Mux;
use ob_top_cmd::{Actions, App, Done, Due, Failure, Job, Refresher, Rows, Snapshot, Source};

use crate::panel::Panel;
use crate::press::drain_presses;
use crate::read::{Cleanable, System, workspace_scope};
use crate::snapshot::Scope;
use crate::task::Task;
use crate::top_run::without_via_ob;

/// The server's rebuild of the cache: none when no server answers, else how it went.
pub type Serve = Arc<dyn Fn(&str, bool) -> Option<Result<(), String>> + Send + Sync>;

/// Begins removing a workspace and leaves its tab: a message when it said something.
pub type Remove<'a> = &'a dyn Fn(&str) -> Option<String>;

/// How often a focused pane rebuilds the cache, in ms.
const REFRESH_MS: u64 = 60_000;

/// How often a hidden tab's pane still reads, in ms.
const HIDDEN_POLL_MS: i64 = 30_000;

/// How long a height fit that failed waits before the next is sent.
const FIT_RETRY: Duration = Duration::from_secs(5);

/// The command that stands in for one that is not installed.
const ALT_COMMANDS: &[(&str, &str)] = &[("zed", "zeditor")];

/// Milliseconds since the epoch.
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

/// What a host is made of.
pub(crate) struct Parts<'a> {
    pub env: &'a Env,
    pub ws: String,
    /// What the panel covers; none: the workspace's own claims, read each time.
    pub scope: Option<Scope>,
    pub mux: &'a dyn Mux,
    pub own: Vec<String>,
    pub serve: Serve,
    pub remove: Remove<'a>,
    pub cleanable: Cleanable<'a>,
    pub panel: Option<Panel<'a>>,
}

/// Height fits sent to the multiplexer: one in flight, remembered once one took.
#[derive(Debug, Default)]
struct Fit {
    flight: Option<(Task<bool>, usize)>,
    took: Option<usize>,
    sent: Option<Instant>,
}

/// The pane's host on this machine.
pub(crate) struct Machine<'a> {
    env: &'a Env,
    ws: String,
    scope: Option<Scope>,
    system: System<'a>,
    mux: &'a dyn Mux,
    own: Vec<String>,
    serve: Serve,
    remove: Remove<'a>,
    refresh: Option<Task<Result<(), Failure>>>,
    jobs: Vec<(Job, Task<Done>)>,
    fit: Fit,
    panel: Option<Panel<'a>>,
}

impl std::fmt::Debug for Machine<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Machine")
            .field("ws", &self.ws)
            .finish_non_exhaustive()
    }
}

impl<'a> Machine<'a> {
    pub(crate) fn new(parts: Parts<'a>) -> Self {
        Self {
            env: parts.env,
            system: System::new(parts.env, parts.cleanable),
            ws: parts.ws,
            scope: parts.scope,
            mux: parts.mux,
            own: parts.own,
            serve: parts.serve,
            remove: parts.remove,
            refresh: None,
            jobs: Vec::new(),
            fit: Fit::default(),
            panel: parts.panel,
        }
    }
}

/// The first line a child said, without its `overbridge: ` prefix, as the message row shows a run: whether it worked, and what it said.
pub(crate) fn outcome(
    words: &[String],
    result: std::io::Result<ob_spawn::Captured>,
    limit: Duration,
) -> (bool, String) {
    match result {
        Ok(done) => {
            let text = if done.success || done.stderr.is_empty() {
                &done.stdout
            } else {
                &done.stderr
            };
            let first = text.lines().map(str::trim).find(|line| !line.is_empty());
            let said = first.map_or_else(
                || {
                    format!(
                        "{} {}",
                        words.join(" "),
                        if done.success { "done" } else { "failed" }
                    )
                },
                |line| line.strip_prefix("overbridge: ").unwrap_or(line).to_owned(),
            );

            (done.success, said)
        }
        Err(fault) if fault.kind() == std::io::ErrorKind::TimedOut => (
            false,
            format!(
                "timed out after {}s. Check the PR before retrying",
                limit.as_secs()
            ),
        ),
        Err(fault) => (false, format!("could not run {}: {fault}", words.join(" "))),
    }
}

fn run_own(
    own: &[String],
    words: &[String],
    limit: Duration,
) -> std::io::Result<ob_spawn::Captured> {
    let Some((program, lead)) = own.split_first() else {
        return Err(std::io::Error::other("no command to run overbridge with"));
    };
    let mut command = Command::new(program);

    command.args(lead).args(words);
    without_via_ob(&mut command);

    ob_spawn::capture(&mut command, limit)
}

/// `owner/name` of a GitHub remote URL (ssh or https); none for any other host.
pub(crate) fn owner_repo(url: &str) -> Option<String> {
    let rest = url.split_once("github.com")?.1;
    let rest = rest.strip_prefix(':').or_else(|| rest.strip_prefix('/'))?;
    let rest = rest.trim().trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;

    (!owner.is_empty()
        && !name.is_empty()
        && !name.contains('/')
        && !rest.contains(char::is_whitespace))
    .then(|| format!("{owner}/{name}"))
}

fn slug_of_dir(dir: &str, limit: Duration) -> Option<String> {
    let mut command = Command::new("git");

    command.args(["-C", dir, "remote", "get-url", "origin"]);

    let got = ob_spawn::capture(&mut command, limit).ok()?;

    got.success.then(|| owner_repo(got.stdout.trim())).flatten()
}

/// The `ob` words that carry out `job` for `ws`; `slug` names the GitHub repo of a checkout.
fn words_for(
    job: &Job,
    snap: &Snapshot,
    ws: &str,
    slug: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<String>, Failure> {
    let words = |list: &[&str]| list.iter().map(|word| (*word).to_owned()).collect();
    let gone = || Failure("that button is no longer there".to_owned());
    let pr_ref = |pr: &ob_top_cmd::PrTarget| {
        slug(&pr.dir)
            .map(|slug| format!("{slug}#{}", pr.number))
            .ok_or_else(|| Failure(format!("PR #{}: no repo to act on", pr.number)))
    };

    Ok(match job {
        Job::Start(at) | Job::Stop(at) => {
            let app = snap.apps.get(*at).ok_or_else(gone)?;
            let verb = if matches!(job, Job::Start(_)) {
                "start"
            } else {
                "stop"
            };

            words(&["app", &app.id, verb, "--ws", ws, "--repo", &app.repo])
        }
        Job::Run(at) => {
            let custom = snap.custom.get(*at).ok_or_else(gone)?;

            words(&["top", "run", &custom.id, "--ws", ws, "--repo", &custom.repo])
        }
        Job::Pane(pane) => words(&["layout", "pane", ws, pane.name()]),
        Job::Ready { pr, ready } => words(&[
            "prs",
            "act",
            if *ready { "ready" } else { "draft" },
            &pr_ref(pr)?,
        ]),
        Job::Merge(pr) => words(&["prs", "act", "merge", &pr_ref(pr)?]),
    })
}

fn on_path(name: &str) -> bool {
    if name.contains('/') {
        return Path::new(name).is_file();
    }

    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
}

/// `cmd`, or its alternative when only that is installed.
pub(crate) fn resolved(cmd: &[String], installed: &dyn Fn(&str) -> bool) -> Vec<String> {
    let Some((head, rest)) = cmd.split_first() else {
        return Vec::new();
    };
    let alt = ALT_COMMANDS
        .iter()
        .find(|(name, _)| name == head)
        .map(|(_, alt)| *alt)
        .filter(|alt| !installed(head) && installed(alt));

    alt.map_or_else(
        || cmd.to_vec(),
        |alt| {
            std::iter::once(alt.to_owned())
                .chain(rest.iter().cloned())
                .collect()
        },
    )
}

fn detached(program: &str, args: &[String]) -> bool {
    use std::os::unix::process::CommandExt as _;

    let mut command = Command::new(program);

    without_via_ob(&mut command);

    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .is_ok()
}

fn refresh_run(
    serve: &Serve,
    own: &[String],
    ws: &str,
    force: bool,
    limit: Duration,
) -> Result<(), Failure> {
    // through the server when it is up; otherwise a child process rebuilds the cache
    if let Some(served) = serve(ws, force) {
        return served.map_err(Failure);
    }
    let mut words: Vec<String> = ["top", "refresh", "--ws", ws]
        .iter()
        .map(|word| (*word).to_owned())
        .collect();

    if force {
        words.push("--force".to_owned());
    }

    match run_own(own, &words, limit) {
        Ok(done) if done.success => Ok(()),
        Err(fault) if fault.kind() == std::io::ErrorKind::TimedOut => {
            Err(Failure("timed out".to_owned()))
        }
        other => Err(Failure(outcome(&words, other, limit).1)),
    }
}

impl Source for Machine<'_> {
    fn read(&mut self) -> Snapshot {
        let scope = self
            .scope
            .clone()
            .unwrap_or_else(|| workspace_scope(self.env, &self.ws));
        let mut snap = self.system.snapshot(&self.ws, &scope);
        let held = self
            .panel
            .as_ref()
            .and_then(|panel| panel.message(now_ms()));

        if let Some(message) = held {
            snap.message = Some(message.to_owned());
        }

        snap
    }

    fn now_ms(&self) -> u64 {
        now_ms()
    }

    fn due(&mut self, last_reload: u64, last_refresh: u64) -> Due {
        let now = now_ms();
        let stamp = |ms: u64| i64::try_from(ms).unwrap_or(i64::MAX);
        let view = ob_mux::view::read(&self.env.meta(), self.mux, stamp(now));
        let focused = ob_mux::view::is_focused(&self.ws, &view);

        if let Some(panel) = self.panel.as_mut() {
            panel.tick(now, focused);
        }

        // a hidden tab reads rarely and leaves the git and gh refresh until it is focused
        if focused && now.saturating_sub(last_refresh) >= REFRESH_MS {
            Due::Refresh
        } else if ob_mux::view::should_poll(
            &self.ws,
            &view,
            stamp(last_reload),
            stamp(now),
            HIDDEN_POLL_MS,
        ) {
            Due::Reload
        } else {
            Due::Idle
        }
    }

    fn presses(&mut self) -> Vec<String> {
        drain_presses(&self.env.meta(), &self.ws, now_ms())
    }

    fn last_log(&mut self, app: &App) -> String {
        let path = ob_apps::log_path(&self.env.root, &self.ws, &app.repo, &app.id);
        let line = std::fs::read_to_string(&path).map_or_else(
            |_missing| "no log yet".to_owned(),
            |text| {
                text.trim_end()
                    .lines()
                    .last()
                    .unwrap_or_default()
                    .to_owned()
            },
        );

        format!("{}: {line}", path.display())
    }
}

impl Refresher for Machine<'_> {
    fn begin_refresh(&mut self, force: bool) {
        let (serve, own, ws) = (Arc::clone(&self.serve), self.own.clone(), self.ws.clone());

        let limit = self.system.limits().child;

        self.refresh = Some(Task::start(move || {
            refresh_run(&serve, &own, &ws, force, limit)
        }));
    }

    fn poll_refresh(&mut self) -> Option<Result<(), Failure>> {
        let done = self
            .refresh
            .as_ref()?
            .poll(|| Err(Failure("the refresh ended without an answer".to_owned())));

        if done.is_some() {
            self.refresh = None;
        }

        done
    }
}

impl Actions for Machine<'_> {
    fn begin(&mut self, job: &Job, snap: &Snapshot) -> Result<(), Failure> {
        if let (Job::Pane(_), Some(panel)) = (job, self.panel.as_mut()) {
            panel.press(job);

            return Ok(());
        }
        let limits = self.system.limits();
        let words = words_for(job, snap, &self.ws, &|dir| slug_of_dir(dir, limits.git))?;
        let own = self.own.clone();
        let owner = job.clone();

        self.jobs.push((
            job.clone(),
            Task::start(move || {
                let (ok, message) =
                    outcome(&words, run_own(&own, &words, limits.child), limits.child);

                Done {
                    job: owner,
                    ok,
                    message,
                }
            }),
        ));

        Ok(())
    }

    fn poll(&mut self) -> Option<Done> {
        if let Some(done) = self.panel.as_mut().and_then(Panel::take_done) {
            return Some(done);
        }
        let (at, done) = self.jobs.iter().enumerate().find_map(|(at, (job, task))| {
            task.poll(|| Done {
                job: job.clone(),
                ok: false,
                message: "the command ended without an answer".to_owned(),
            })
            .map(|done| (at, done))
        })?;

        drop(self.jobs.remove(at));

        Some(done)
    }

    fn open(&mut self, url: &str) {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };

        // no opener installed is not an error the pane can act on
        let _opened = detached(opener, &[url.to_owned()]);
    }

    fn spawn(&mut self, cmd: &[String]) -> bool {
        let found = resolved(cmd, &on_path);

        found
            .split_first()
            .is_some_and(|(program, args)| detached(program, args))
    }

    fn remove(&mut self) -> Option<String> {
        (self.remove)(&self.ws)
    }
}

impl Rows for Machine<'_> {
    fn fit_rows(&mut self, rows: usize) -> bool {
        let answered = self
            .fit
            .flight
            .as_ref()
            .and_then(|(task, asked)| task.poll(|| false).map(|ok| (ok, *asked)));

        if let Some((ok, asked)) = answered {
            self.fit.flight = None;

            if ok {
                self.fit.took = Some(asked);
                self.fit.sent = None;
            }
        }

        if self.fit.took == Some(rows) {
            return true;
        }

        if self.fit.flight.is_some() || self.fit.sent.is_some_and(|at| at.elapsed() < FIT_RETRY) {
            return false;
        }
        let Some(pane) = self.mux.own_pane_id().map(str::to_owned) else {
            return false;
        };
        let limit = self.system.limits().child;
        let (own, words) = (
            self.own.clone(),
            vec![
                "layout".to_owned(),
                "fit".to_owned(),
                pane,
                rows.to_string(),
            ],
        );

        self.fit.sent = Some(Instant::now());
        self.fit.flight = Some((
            Task::start(move || run_own(&own, &words, limit).is_ok_and(|done| done.success)),
            rows,
        ));

        false
    }
}

#[cfg(test)]
mod tests {
    use ob_spawn::Captured;
    use pretty_assertions::assert_eq;

    use super::*;

    fn said(success: bool, stdout: &str, stderr: &str) -> Captured {
        Captured {
            success,
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
        }
    }

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn a_run_says_its_first_line() {
        let cases = [
            (
                Ok(said(true, "\nstarted web\nmore", "")),
                (true, "started web"),
            ),
            (
                Ok(said(false, "out", "overbridge: no such app\n")),
                (false, "no such app"),
            ),
            (Ok(said(false, "only out", "")), (false, "only out")),
            (Ok(said(true, "", "")), (true, "app web start done")),
            (Ok(said(false, "", "")), (false, "app web start failed")),
            (
                Err(std::io::Error::from(std::io::ErrorKind::TimedOut)),
                (false, "timed out after 120s. Check the PR before retrying"),
            ),
        ];

        for (result, (ok, message)) in cases {
            assert_eq!(
                outcome(
                    &words(&["app", "web", "start"]),
                    result,
                    Duration::from_secs(120)
                ),
                (ok, message.to_owned())
            );
        }
    }

    #[test]
    fn a_github_remote_names_owner_and_repo() {
        let cases = [
            ("git@github.com:acme/api.git", Some("acme/api")),
            ("https://github.com/acme/api", Some("acme/api")),
            ("https://github.com/acme/api.git/", Some("acme/api")),
            ("https://gitlab.com/acme/api.git", None),
            ("https://github.com/acme", None),
        ];

        for (url, want) in cases {
            assert_eq!(owner_repo(url), want.map(str::to_owned), "{url}");
        }
    }

    #[test]
    fn zed_gives_way_to_zeditor_only_when_that_alone_is_installed() {
        let only_zeditor = |name: &str| name == "zeditor";
        let both = |_name: &str| true;
        let neither = |_name: &str| false;
        let cmd = words(&["zed", "/w/api"]);

        assert_eq!(resolved(&cmd, &only_zeditor), words(&["zeditor", "/w/api"]));
        assert_eq!(resolved(&cmd, &both), cmd);
        assert_eq!(resolved(&cmd, &neither), cmd);
        assert_eq!(
            resolved(&words(&["code", "."]), &only_zeditor),
            words(&["code", "."])
        );
    }

    fn no_slug(_dir: &str) -> Option<String> {
        None
    }

    #[test]
    fn a_press_becomes_the_ob_words_that_carry_it_out() {
        let snap: Snapshot = serde_json::from_str(
            r#"{"ws":"w1","dir":"/w/w1","links":[],"apps":[{"repo":"api","id":"web","label":"Web","status":"stopped","available":true,"port":null,"url":null}],
                "headline":null,"title":null,"usage":null,"ide":null,"editor":null,"panes":null,"back":null,"cleanup":false,"message":null,
                "custom":[{"repo":"api","id":"deploy","label":"Deploy","side":"right","run":true,"env":{},"url":null,"text":null,"color":null}]}"#,
        )
        .expect("snapshot");

        assert_eq!(
            words_for(&Job::Start(0), &snap, "w1", &no_slug).ok(),
            Some(words(&[
                "app", "web", "start", "--ws", "w1", "--repo", "api"
            ]))
        );
        assert_eq!(
            words_for(&Job::Stop(0), &snap, "w1", &no_slug).ok(),
            Some(words(&[
                "app", "web", "stop", "--ws", "w1", "--repo", "api"
            ]))
        );
        assert_eq!(
            words_for(&Job::Run(0), &snap, "w1", &no_slug).ok(),
            Some(words(&[
                "top", "run", "deploy", "--ws", "w1", "--repo", "api"
            ]))
        );
        assert_eq!(
            words_for(&Job::Pane(ob_top_cmd::Pane::Diff), &snap, "w1", &no_slug).ok(),
            Some(words(&["layout", "pane", "w1", "diff"]))
        );
        assert_eq!(
            words_for(&Job::Start(3), &snap, "w1", &no_slug),
            Err(Failure("that button is no longer there".to_owned()))
        );
    }

    fn target(number: u64, dir: &str) -> ob_top_cmd::PrTarget {
        ob_top_cmd::PrTarget {
            repo: "api".to_owned(),
            number,
            dir: dir.to_owned(),
            draft: false,
            stack: Vec::new(),
        }
    }

    #[test]
    fn a_pr_press_becomes_prs_act_on_the_slug_and_number() {
        let snap: Snapshot = serde_json::from_str(r#"{"ws":"w1","dir":"/w/w1","links":[],"apps":[],"headline":null,"title":null,"usage":null,"ide":null,"editor":null,"panes":null,"back":null,"cleanup":false,"message":null,"custom":[]}"#)
            .expect("snapshot");
        let slug = |dir: &str| (dir == "/w/api").then(|| "acme/api".to_owned());
        let cases = [
            (
                Job::Ready {
                    pr: target(7, "/w/api"),
                    ready: true,
                },
                Ok(words(&["prs", "act", "ready", "acme/api#7"])),
            ),
            (
                Job::Ready {
                    pr: target(7, "/w/api"),
                    ready: false,
                },
                Ok(words(&["prs", "act", "draft", "acme/api#7"])),
            ),
            (
                Job::Merge(target(12, "/w/api")),
                Ok(words(&["prs", "act", "merge", "acme/api#12"])),
            ),
            (
                Job::Merge(target(7, "/w/elsewhere")),
                Err(Failure("PR #7: no repo to act on".to_owned())),
            ),
            (
                Job::Ready {
                    pr: target(7, "/w/elsewhere"),
                    ready: true,
                },
                Err(Failure("PR #7: no repo to act on".to_owned())),
            ),
        ];

        for (job, want) in cases {
            assert_eq!(words_for(&job, &snap, "w1", &slug), want, "{job:?}");
        }
    }
}
