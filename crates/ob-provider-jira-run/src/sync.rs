//! The tracker sync's port over Jira's REST API, with the account of jira-cli's own config.

use std::cell::RefCell;

use ob_workitem::{StatusWrite, SyncProvider, SyncTarget};
use serde_json::Value;

use crate::jira_fill::fill;
use crate::jira_rest::{Rest, RouteFile};
use crate::jira_sync::JiraSync;

pub const SYNC: SyncProvider = SyncProvider {
    name: "jira",
    tickets: true,
    slug,
    assign,
    unassign,
    open,
    status,
    fill: Some(fill_claimed),
};

/// The account jira-cli is set up with, refused when the claim was written for another server.
fn account(target: &SyncTarget<'_>) -> Result<Rest, String> {
    let rest = Rest::load(&|key: &str| std::env::var(key).ok())?;

    if target.slug.is_some_and(|held| held != rest.server()) {
        return Err("jira: jira-cli now points at another server than this claim's".to_owned());
    }

    Ok(rest)
}

fn routes(target: &SyncTarget<'_>, rest: &Rest) -> RouteFile {
    RouteFile {
        path: target.env.meta().join("jira-transitions.json"),
        server: rest.server().to_owned(),
        failed: RefCell::default(),
    }
}

fn with<Out>(
    target: &SyncTarget<'_>,
    work: impl FnOnce(&JiraSync<'_>) -> Result<Out, String>,
) -> Result<Out, String> {
    let rest = account(target)?;
    let routes = routes(target, &rest);

    work(&JiraSync {
        api: &rest,
        routes: &routes,
    })
}

fn slug(target: &SyncTarget<'_>) -> Result<String, String> {
    account(target).map(|rest| rest.server().to_owned())
}

fn assign(target: &SyncTarget<'_>) -> Result<bool, String> {
    with(target, |jira| jira.assign(target.id))
}

fn unassign(target: &SyncTarget<'_>) -> Result<(), String> {
    with(target, |jira| jira.unassign(target.id))
}

fn open(target: &SyncTarget<'_>) -> Result<bool, String> {
    with(target, |jira| jira.is_open(target.id))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the port answers none for a tracker with no board to write to"
)]
fn status(target: &SyncTarget<'_>, option: &str, later: &[&str]) -> Option<StatusWrite> {
    let rest = match account(target) {
        Ok(rest) => rest,
        Err(why) => {
            return Some(StatusWrite {
                warning: None,
                moved: Err(why),
            });
        }
    };
    let routes = routes(target, &rest);
    let moved = JiraSync {
        api: &rest,
        routes: &routes,
    }
    .move_to(target.id, option, later);

    Some(StatusWrite {
        warning: routes.failed.take(),
        moved,
    })
}

fn fill_claimed(target: &SyncTarget<'_>, sync: &Value) -> Result<Vec<String>, String> {
    let rest = account(target)?;

    fill(&rest, target.id, sync, rest.board())
}
