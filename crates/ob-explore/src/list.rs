//! The repo list on the left of the @explore tab: Enter or a click opens that repo's panel beside it.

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

use crate::panes::{
    EXPLORE_TAB, Host, apps_to_stop, close_explore_panes, explore_dir, open_panel_repo, show_panel,
};
use crate::picker::{View, hit, render};
use crate::repos::{branch_of, initial_selection, repo_names};

/// Redraw while the tab is focused, so the open marker follows the panel.
const LIST_POLL_MS: i64 = 2_000;

/// A sync can clone a repo.
const SYNC_LIMIT: Duration = Duration::from_mins(15);

/// Drained on its own thread so a full pipe never stalls the child.
fn read_all(pipe: Option<std::process::ChildStderr>) -> impl FnOnce() -> String + Send + 'static {
    move || {
        let mut text = String::new();

        if let Some(mut open_pipe) = pipe {
            open_pipe.read_to_string(&mut text).unwrap_or_default();
        }

        text
    }
}

/// Empty when it said nothing and succeeded.
fn sync_message(status: Option<std::process::ExitStatus>, said: &str) -> String {
    let Some(done) = status else {
        return "Sync failed: timed out".to_owned();
    };

    if done.success() {
        return said.to_owned();
    }

    if said.is_empty() {
        let code = done
            .code()
            .map_or_else(|| "signal".to_owned(), |code| code.to_string());

        return format!("Sync failed: exit {code}");
    }

    format!("Sync failed: {said}")
}

enum Checkout {
    /// With the note its sync left, if any.
    Ready(Option<String>),
    /// Why there is none.
    Missing(String),
}

struct List<'a> {
    host: Host<'a>,
    stop_apps: crate::StopApps,
    meta: PathBuf,
    repos: Vec<String>,
    selected: usize,
    message: Option<String>,
    open: Option<String>,
    /// Opened by [`Pane::work`].
    asked: Option<String>,
}

impl List<'_> {
    fn dir(&self, repo: &str) -> PathBuf {
        explore_dir(self.host.root, repo)
    }

    fn has_checkout(&self, repo: &str) -> bool {
        self.dir(repo).exists()
    }

    /// Runs `overbridge explore sync <repo>` as a child; the message is empty on success.
    fn sync(&self, repo: &str) -> String {
        let Some((program, rest)) = self.host.self_command.split_first() else {
            return "Sync failed: no command to run".to_owned();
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
            Err(error) => return format!("Sync failed: {error}"),
        };
        let reader = thread::spawn(read_all(child.stderr.take()));
        let status = wait_within(&mut child, SYNC_LIMIT);
        let said = reader.join().unwrap_or_default().trim().to_owned();

        sync_message(status, &said)
    }

    fn ensure_checkout(&self, repo: &str) -> Checkout {
        if self.has_checkout(repo) {
            return Checkout::Ready(None);
        }

        let note = self.sync(repo);

        if self.has_checkout(repo) {
            return Checkout::Ready(Some(note).filter(|text| !text.is_empty()));
        }

        Checkout::Missing(if note.is_empty() {
            format!("Could not check out {repo}")
        } else {
            note
        })
    }

    /// Also stops the last repo's apps; returns a message for the list.
    fn open_repo(&self, repo: &str) -> Option<String> {
        let before = open_panel_repo(&self.host.mux.list_panes());
        let shown = before.as_deref() == Some(repo);

        if shown && self.has_checkout(repo) {
            // an open panel does not restart, so its startup sync does not run; a pick still brings the checkout up to date
            return Some(self.sync(repo)).filter(|note| !note.is_empty());
        }

        let note = match self.ensure_checkout(repo) {
            Checkout::Missing(why) => return Some(why),
            Checkout::Ready(note) => note,
        };
        let stopped =
            apps_to_stop(before, repo).and_then(|stale| (self.stop_apps)(self.host.root, &stale));

        show_panel(repo, &self.host).or(stopped).or(note)
    }

    fn checked_out(&self) -> HashSet<String> {
        self.repos
            .iter()
            .filter(|repo| self.has_checkout(repo))
            .cloned()
            .collect()
    }

    /// [`Pane::work`] makes the checkout and panel, after the list has drawn why it waits.
    fn ask(&mut self, at: usize) -> Flow {
        let Some(repo) = self.repos.get(at).cloned() else {
            return Flow::Stay;
        };

        self.selected = at;

        if !self.has_checkout(&repo) {
            self.message = Some(format!(
                "Checking out {repo} on {}…",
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

/// A terminal that cannot go raw is not a terminal.
pub(crate) fn run(
    env: &Env,
    host: Host<'_>,
    stop_apps: crate::StopApps,
    err: &mut dyn std::io::Write,
) -> i32 {
    let meta = env.meta();
    let repos = repo_names(env.root.as_path());
    let open = open_panel_repo(&host.mux.list_panes());
    let selected = initial_selection(&repos, open.as_deref());
    let mut list = List {
        host,
        stop_apps,
        meta,
        repos,
        selected,
        message: None,
        open,
        asked: None,
    };

    if run_terminal(&mut list, LIST_POLL_MS).is_err() {
        // a closed stderr cannot be reported anywhere
        writeln!(err, "overbridge explore needs a terminal").unwrap_or_default();

        return 1;
    }

    0
}
