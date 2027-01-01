//! The top item of a Jira ticket: its title, page and the tickets above it.

use ob_config::{Tracker, tracker};
use ob_refresh::top_port::{Facts, ItemRead, ItemSettings, Node, TopProvider};
use ob_tickets::Tickets;
use serde_json::Value;

use crate::ticket::{STYLE, Ticket, lineage, page as page_of, view};

pub const TOP: TopProvider = TopProvider {
    name: "jira",
    settings,
    page,
    title,
    lineage: climb,
};

/// A block with no `url` has no page to show.
fn settings(block: &Value) -> Option<ItemSettings> {
    let Tracker::Jira(project) = tracker(block)? else {
        return None;
    };
    let url = block.get("url").and_then(Value::as_str);
    let tickets = Tickets::new(STYLE, &project, url);

    tickets
        .url()
        .is_some()
        .then_some(ItemSettings { project, tickets })
}

fn page(settings: &ItemSettings, _: &mut ItemRead<'_>, id: &str) -> Option<String> {
    page_of(&settings.tickets, &settings.tickets.normalize(id))
}

fn ticket(read: &ItemRead<'_>, key: &str) -> Option<Ticket> {
    let text = read.out(&[&["jira"], view(key).as_slice()].concat())?;

    Ticket::parse(&text)
}

fn title(settings: &ItemSettings, read: &mut ItemRead<'_>, id: &str) -> Option<String> {
    ticket(read, &settings.tickets.normalize(id))?
        .summary
        .filter(|text| !text.is_empty())
}

fn climb(settings: &ItemSettings, read: &mut ItemRead<'_>, id: &str) -> Option<Vec<Node>> {
    lineage(settings.tickets.normalize(id), |key| ticket(read, key))
        .into_iter()
        .map(|(key, ticket)| {
            Some(Node {
                title: ticket.summary.unwrap_or_default(),
                status: ticket.status.unwrap_or_default(),
                url: page(settings, read, &key)?,
                id: key,
                labels: ticket.labels,
                facts: Facts {
                    category: ticket.category,
                    assignee: ticket.assignee,
                    kind: ticket.kind,
                    hidden: false,
                    stale: false,
                },
            })
        })
        .collect()
}
