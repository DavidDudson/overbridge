//! The tracker ports over Jira, run through `jira`.

mod items;
mod jira_fill;
mod jira_rest;
mod jira_sync;
mod link;
mod sync;
mod top;
mod work;
mod work_rows;

use std::path::Path;

use ob_tickets::jira::{Ticket, view};
use ob_tickets::{Run, StatusProvider, Tickets};

pub use items::ITEMS;
pub use link::LINK;
pub use sync::SYNC;
pub use top::TOP;
pub use work::WORK;

pub const STATUS: StatusProvider = StatusProvider { name: "jira", done };

#[expect(
    clippy::unnecessary_wraps,
    reason = "the port's signature: another tracker's read can fail"
)]
fn done(tickets: &Tickets, id: &str, _dir: &Path, run: &Run<'_>) -> Result<Option<bool>, String> {
    let key = tickets.normalize(id);
    let said = run(&[&["jira"], view(&key).as_slice()].concat());
    let category = said
        .ok
        .then(|| Ticket::parse(&said.stdout))
        .flatten()
        .and_then(|ticket| ticket.category);

    Ok(category.map(|category| category == "done"))
}
