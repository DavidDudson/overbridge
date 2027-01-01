//! The tracker ports over GitHub Issues, run through `gh`.

mod board;
mod issues;
mod items;
mod link;
pub mod project;
mod sync;
mod top;
mod work;

use std::path::Path;

use ob_tickets::{Run, StatusProvider, Tickets};

use crate::issues::{REPO_VIEW, issue_view};

pub use items::ITEMS;
pub use link::LINK;
pub use sync::SYNC;
pub use top::TOP;
pub use work::WORK;

pub const STATUS: StatusProvider = StatusProvider {
    name: "github",
    style: issues::STYLE,
    done,
};

fn done(tickets: &Tickets, id: &str, dir: &Path, run: &Run<'_>) -> Result<Option<bool>, String> {
    let repo = repo_of(tickets, dir, run)?;
    let number = tickets.normalize(id);
    let words = issue_view(&number, &repo, "state", ".state");
    let said = run(&[&["gh"], words.as_slice()].concat());

    Ok((said.ok && !said.stdout.is_empty()).then(|| said.stdout == "CLOSED"))
}

/// `owner/repo`: the project itself, or the repo `gh` says the folder belongs to.
fn repo_of(tickets: &Tickets, dir: &Path, run: &Run<'_>) -> Result<String, String> {
    if tickets.project().parse::<ob_ids::RepoSlug>().is_ok() {
        return Ok(tickets.project().to_owned());
    }
    let said = run(&[&["gh"], REPO_VIEW.as_slice()].concat());

    if !said.ok || said.stdout.is_empty() {
        let why = if said.stderr.is_empty() {
            "gh printed nothing"
        } else {
            &said.stderr
        };

        return Err(format!(
            "github: cannot tell which repo '{}' belongs to: {why}",
            dir.display()
        ));
    }

    Ok(said.stdout)
}
