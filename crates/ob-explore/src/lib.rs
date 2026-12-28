//! `overbridge explore`: the @explore tab, a detached checkout of each repo's default branch to run its apps and open
//! in the editor without claiming anything.
//!
//! This crate draws the repo list (`ob explore`) and opens the panel and terminal panes; `explore sync` is `ob-work`,
//! `explore shell` is `ob-check`'s shell, and `explore panel` is the top panel.

mod list;
mod panes;
mod picker;
mod repos;

use ob_cli::Env;
use ob_mux::Mux;

pub use panes::{EXPLORE_TAB, Host as Panes, explore_dir, show_terminal, toggle_terminal};

/// Only the bare list; `run` leaves a following word to other commands.
pub const ROUTES: &[&[&str]] = &[&["explore"]];

pub struct Io<'a> {
    pub mux: &'a dyn Mux,
    /// Runs `overbridge`, for the panes and syncs it starts.
    pub self_command: &'a [String],
    pub err: &'a mut dyn std::io::Write,
    /// Stops the apps of a repo's checkout and returns what failed (`ob_work::stop_explore_apps`).
    pub stop_apps: StopApps,
}

/// Given the root and the repo.
pub type StopApps = fn(&std::path::Path, &str) -> Option<String>;

impl std::fmt::Debug for Io<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Io").finish_non_exhaustive()
    }
}

/// `None` for another `explore` command.
pub fn run(env: &Env, args: &[String], io: &mut Io<'_>) -> Option<i32> {
    let [only] = args else {
        return None;
    };

    (only == "explore").then(|| {
        let host = panes::Host {
            mux: io.mux,
            self_command: io.self_command,
            root: &env.root,
        };

        list::run(env, host, io.stop_apps, io.err)
    })
}
