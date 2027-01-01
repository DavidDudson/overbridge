//! The tracker ports over Jira, run through `jira`.

mod adf;
mod doc;
mod items;
mod jira_fill;
mod jira_rest;
mod jira_sync;
mod link;
mod reader;
mod sync;
mod ticket;
mod top;
mod work;
mod work_rows;

use std::path::Path;

use ob_tickets::{ReplyProvider, Run, Said, StatusProvider, Tickets};

use crate::ticket::{Ticket, is_written_key, view};

pub use items::ITEMS;
pub use link::LINK;
pub use sync::SYNC;
pub use top::TOP;
pub use work::WORK;

pub const STATUS: StatusProvider = StatusProvider {
    name: "jira",
    style: ticket::STYLE,
    done,
};

pub const REPLY: ReplyProvider = ReplyProvider {
    name: "jira",
    label: "a Jira key",
    claims: is_written_key,
    comment,
};

fn comment(key: &str, body: &str, run: &Run<'_>) -> Said {
    run(&[
        "jira",
        "issue",
        "comment",
        "add",
        "--no-input",
        "--",
        key,
        body,
    ])
}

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
