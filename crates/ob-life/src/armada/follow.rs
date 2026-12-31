//! A ticket filed from an armada's workspace joins that armada.

use ob_armada::{Armada, Item, check, follow, works_in};
use ob_fs::SystemPace;
use ob_fs::inbox::Once;
use ob_inbox::Sender;
use ob_inbox::push_once;
use ob_work::Filed;
use serde_json::Value;

use super::store;
use super::tick::ORCHESTRATOR;
use crate::caller::current_caller;
use crate::failure::Failure;
use crate::state::{read_state_value, record_in};
use crate::{Ctx, journal};

fn bare(id: &str) -> &str {
    id.strip_prefix('#').unwrap_or(id)
}

/// Whether the workspace `ws` existed when `armada` closed: a later one only reuses the name.
fn was_there(ctx: &Ctx<'_>, ws: &str, armada: &Armada) -> Result<bool, Failure> {
    let state = read_state_value(ctx)?;
    let created = state
        .as_ref()
        .and_then(|root| record_in(root, ws))
        .and_then(|record| record.get("created"))
        .and_then(Value::as_str);

    Ok(match (created, armada.closed_at) {
        (Some(created), Some(closed)) => created <= ob_time::iso_text(closed).as_str(),
        _ => true,
    })
}

/// The armada the workspace `ws` works for: an unfinished one, else a finished or closed one.
fn home(ctx: &Ctx<'_>, ws: &str) -> Result<Option<Armada>, Failure> {
    let mut open: Vec<Armada> = store::all(ctx)?
        .into_iter()
        .filter(|armada| works_in(armada, ws))
        .collect();

    open.sort_by_key(Armada::done);
    if let Some(found) = open.into_iter().next() {
        return Ok(Some(found));
    }
    let last = store::closed(ctx)?
        .into_iter()
        .rev()
        .find(|armada| works_in(armada, ws));

    match last {
        Some(armada) if was_there(ctx, ws, &armada)? => Ok(Some(armada)),
        _ => Ok(None),
    }
}

/// Add `ticket` to `home`; what to say about it.
fn add(ctx: &Ctx<'_>, ws: &str, home: &Armada, ticket: &Filed<'_>) -> Result<String, Failure> {
    let folder = ctx.env.root.join(ws);
    let repo = ticket
        .dir
        .strip_prefix(&folder)
        .ok()
        .and_then(|inside| inside.components().next())
        .and_then(|first| first.as_os_str().to_str())
        .or_else(|| {
            home.items
                .iter()
                .find(|item| item.workspace.as_deref() == Some(ws))
                .map(|item| item.repo.as_str())
        })
        .unwrap_or_default();
    let item = Item {
        repo: repo.to_owned(),
        id: bare(ticket.id).to_owned(),
        title: ticket.title.to_owned(),
        ..Item::default()
    };
    let key = item.key();
    let parent = ticket.parent.map(bare);
    let change = |armada: &mut Armada| {
        if !works_in(armada, ws) {
            return Err(Failure::say(format!(
                "a new armada took the name {}",
                armada.name
            )));
        }
        let next = follow(armada, ws, item, parent);

        check(&next).map_err(|fault| Failure::say(fault.to_string()))?;
        *armada = next;

        Ok(armada.clone())
    };
    let next = if home.closed_at.is_some() {
        store::reopen(ctx, home, change)?
    } else {
        store::change(ctx, &home.name, change)?
    };
    let after = next
        .item(&key)
        .map(|found| found.after.join(", "))
        .filter(|after| !after.is_empty())
        .map_or_else(String::new, |after| format!(", after {after}"));
    let reopened = if home.closed_at.is_some() {
        "reopened it and "
    } else {
        ""
    };
    let paused = if next.paused { " (paused)" } else { "" };

    Ok(format!(
        "{reopened}added {key} to armada {}{paused}{after}",
        next.name
    ))
}

/// Add a ticket filed from an armada's workspace to that armada: what to tell the filer, none
/// when the caller works for no armada. One that cannot be added is told to the orchestrator too.
pub(crate) fn join(ctx: &Ctx<'_>, ticket: &Filed<'_>) -> Option<String> {
    let found = current_caller(ctx).and_then(|caller| {
        let Some(ws) = caller.ws else {
            return Ok(None);
        };

        home(ctx, &ws).map(|home| home.map(|home| (ws, home)))
    });
    let (ws, home) = match found {
        Ok(found) => found?,
        Err(fault) => {
            return Some(format!(
                "could not tell whether {} belongs in an armada: {fault}",
                ticket.id
            ));
        }
    };
    let name = home.name.clone();

    let added = add(ctx, &ws, &home, ticket).or_else(|fault| match self::home(ctx, &ws) {
        // a pass closed it between the read and the write
        Ok(Some(again))
            if home.closed_at.is_none() && again.closed_at.is_some() && again.name == name =>
        {
            add(ctx, &ws, &again, ticket)
        }
        _ => Err(fault),
    });

    match added {
        Ok(said) => {
            let note = ob_automation::Note::done(("armada", "follow-up"), &said).target(&name);
            journal(ctx).note(&note);

            Some(said)
        }
        Err(fault) => {
            let said = format!(
                "{} filed by {ws} was not added to armada {name}: {fault}",
                ticket.id
            );
            let id = format!("armada:{name}:follow:{}", ticket.id);
            let message = Once {
                id: &id,
                category: "message",
                priority: 5,
                summary: "a follow-up ticket was left out of its armada",
                body: &said,
                sender: Sender::Orchestrator.key(),
            };

            if !push_once(&ctx.env.meta(), ORCHESTRATOR, &message, &SystemPace) {
                return Some(format!(
                    "{said}. Tell the user: the orchestrator was not told"
                ));
            }

            Some(said)
        }
    }
}
