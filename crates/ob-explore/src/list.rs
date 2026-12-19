//! The repo list on the left of the @explore tab: Enter or a click opens that repo's panel beside it (`exploreList` in `src/explore-run.ts`).

use std::collections::HashSet;
use std::io::Read as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_cli::Env;
use ob_mux::view;
use ob_pane::{Flow, Input, Pane, Size, run as run_terminal};
use ob_spawn::wait_within;

use crate::apps::stop_explore_apps;
use crate::panes::{
    EXPLORE_TAB, Host, apps_to_stop, close_explore_panes, explore_dir, open_panel_repo, show_panel,
};
use crate::picker::{View, hit, render};
use crate::repos::{branch_of, read_selected, repo_names, write_selected};

/// How often the list redraws while its tab is focused, so its open marker follows the panel.
const LIST_POLL_MS: i64 = 2_000;

/// What a sync of one checkout may take: it can clone a repo.
const SYNC_LIMIT: Duration = Duration::from_mins(15);

/// What a sync's stderr said, read to its end on a thread of its own so a full pipe never stalls the child.
fn read_all(pipe: Option<std::process::ChildStderr>) -> impl FnOnce() -> String + Send + 'static {
    move || {
        let mut text = String::new();

        if let Some(mut open_pipe) = pipe {
            open_pipe.read_to_string(&mut text).unwrap_or_default();
        }

        text
    }
}

/// The note a finished sync leaves for the list, empty when it said nothing and succeeded.
fn sync_message(status: Option<std::process::ExitStatus>, said: &str) -> String {
    let Some(done) = status else {
        return "sync failed: timed out".to_owned();
    };

    if done.success() {
        return said.to_owned();
    }

    if said.is_empty() {
        let code = done
            .code()
            .map_or_else(|| "signal".to_owned(), |code| code.to_string());

        return format!("sync failed: exit {code}");
    }

    format!("sync failed: {said}")
}

/// Whether a repo has its checkout, after one was asked for.
enum Checkout {
    /// There is one; the note its sync left, if any.
    Ready(Option<String>),
    /// There is none; why.
    Missing(String),
}

/// The list's state.
struct List<'a> {
    host: Host<'a>,
    meta: PathBuf,
    repos: Vec<String>,
    selected: usize,
    message: Option<String>,
    open: Option<String>,
    /// The repo a key or click asked for, opened by [`Pane::work`].
    asked: Option<String>,
}

impl List<'_> {
    fn dir(&self, repo: &str) -> PathBuf {
        explore_dir(self.host.root, repo)
    }

    fn has_checkout(&self, repo: &str) -> bool {
        self.dir(repo).exists()
    }

    /// Runs `overbridge explore sync <repo>` as a child; a message, empty on success.
    fn sync(&self, repo: &str) -> String {
        let Some((program, rest)) = self.host.self_command.split_first() else {
            return "sync failed: no command to run".to_owned();
        };
        let started = Command::new(program)
            .args(rest)
            .args(["explore", "sync", repo])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match started {
            Ok(child) => child,
            Err(error) => return format!("sync failed: {error}"),
        };
        let reader = thread::spawn(read_all(child.stderr.take()));
        let status = wait_within(&mut child, SYNC_LIMIT);
        let said = reader.join().unwrap_or_default().trim().to_owned();

        sync_message(status, &said)
    }

    /// Make a missing checkout: the note its sync left, or why there is none.
    fn ensure_checkout(&self, repo: &str) -> Checkout {
        if self.has_checkout(repo) {
            return Checkout::Ready(None);
        }

        let note = self.sync(repo);

        if self.has_checkout(repo) {
            return Checkout::Ready(Some(note).filter(|text| !text.is_empty()));
        }

        Checkout::Missing(if note.is_empty() {
            format!("could not check out {repo}")
        } else {
            note
        })
    }

    /// Check `repo` out if it has no checkout yet, stop the last repo's apps, and show its panel; a message for the list.
    fn open_repo(&self, repo: &str) -> Option<String> {
        let shown = open_panel_repo(&self.host.mux.list_panes()).as_deref() == Some(repo);

        if shown && self.has_checkout(repo) {
            // an open panel does not restart, so its startup sync does not run; a pick still brings the checkout up to date
            return Some(self.sync(repo)).filter(|note| !note.is_empty());
        }

        let note = match self.ensure_checkout(repo) {
            Checkout::Missing(why) => return Some(why),
            Checkout::Ready(note) => note,
        };
        let stopped = apps_to_stop(read_selected(&self.meta), repo)
            .and_then(|stale| stop_explore_apps(self.host.root, &stale));

        write_selected(&self.meta, repo);

        show_panel(repo, &self.host).or(stopped).or(note)
    }

    fn checked_out(&self) -> HashSet<String> {
        self.repos
            .iter()
            .filter(|repo| self.has_checkout(repo))
            .cloned()
            .collect()
    }

    /// Ask for `at`'s panel: the checkout and the panel are made by [`Pane::work`], after the list has drawn why it waits.
    fn ask(&mut self, at: usize) -> Flow {
        let Some(repo) = self.repos.get(at).cloned() else {
            return Flow::Stay;
        };

        self.selected = at;

        if !self.has_checkout(&repo) {
            self.message = Some(format!(
                "checking out {repo} on {}…",
                branch_of(self.host.root, &repo)
            ));
        }

        self.asked = Some(repo);

        Flow::Work
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

impl Pane for List<'_> {
    fn render(&self, size: Size) -> Vec<String> {
        render(&View {
            repos: &self.repos,
            selected: self.selected,
            checked_out: &self.checked_out(),
            open: self.open.as_deref(),
            width: size.width,
            height: size.height,
            message: self.message.as_deref(),
        })
    }

    fn on_input(&mut self, input: &Input, size: Size) -> Flow {
        self.message = None;

        let last = self.repos.len().saturating_sub(1);

        match input {
            Input::Click { row, .. } => hit(*row, self.repos.len(), self.selected, size.height)
                .map_or(Flow::Stay, |at| self.ask(at)),
            Input::Key(key) => match key.as_str() {
                "q" | "ctrl-c" => {
                    close_explore_panes(&self.host);

                    Flow::Quit
                }
                "j" | "down" => {
                    self.selected = last.min(self.selected.saturating_add(1));

                    Flow::Stay
                }
                "k" | "up" => {
                    self.selected = self.selected.saturating_sub(1);

                    Flow::Stay
                }
                "g" => {
                    self.selected = 0;

                    Flow::Stay
                }
                "G" => {
                    self.selected = last;

                    Flow::Stay
                }
                "enter" | " " => self.ask(self.selected),
                _ => Flow::Stay,
            },
        }
    }

    fn work(&mut self) {
        if let Some(repo) = self.asked.take() {
            self.message = self.open_repo(&repo);
        }

        self.open = open_panel_repo(&self.host.mux.list_panes());
    }

    fn tick(&mut self) {
        let shared = view::read(&self.meta, self.host.mux, now_ms());

        // the open marker follows a panel closed with q
        if view::is_focused(EXPLORE_TAB, &shared) {
            self.open = open_panel_repo(&self.host.mux.list_panes());
        }
    }
}

/// Run the list in this terminal; the exit code. A terminal that cannot go raw is not a terminal.
pub(crate) fn run(env: &Env, host: Host<'_>, err: &mut dyn std::io::Write) -> i32 {
    let meta = env.meta();
    let repos = repo_names(env.root.as_path());
    let picked = read_selected(&meta);
    let selected = picked
        .as_ref()
        .and_then(|wanted| repos.iter().position(|repo| repo == wanted))
        .unwrap_or_default();
    let open = open_panel_repo(&host.mux.list_panes());
    let mut list = List {
        host,
        meta,
        repos,
        selected,
        message: None,
        open,
        asked: None,
    };

    if let Some(again) = picked.filter(|wanted| list.has_checkout(wanted)) {
        list.message = list.open_repo(&again);
    }

    if run_terminal(&mut list, LIST_POLL_MS).is_err() {
        // a closed stderr cannot be reported anywhere
        writeln!(err, "overbridge explore needs a terminal").unwrap_or_default();

        return 1;
    }

    0
}
