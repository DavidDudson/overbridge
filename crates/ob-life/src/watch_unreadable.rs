//! The blockers pass for repos that stay not found: one inbox event per workspace and repo. Nothing is cleared, and
//! the event's category never thaws, so the waits and the block still wake it.

use std::io::ErrorKind;

use ob_automation::Note;
use ob_fs::SystemPace;
use ob_fs::inbox::Once;
use ob_inbox::push_once;
use ob_proto::state::{State, Workspace};
use ob_watch::{RepoReads, UnreadableRepos, repo_readers, unreadable_step};

use crate::Ctx;
use crate::journal;

/// Where the not-found runs are kept between passes, under the meta folder.
const FILE: &str = "unreadable-repos.json";

/// The kept runs; why when the file is there and cannot be used, so it is not written over.
fn held(ctx: &Ctx<'_>) -> Result<UnreadableRepos, String> {
    match std::fs::read_to_string(ctx.env.meta().join(FILE)) {
        Ok(text) => serde_json::from_str(&text).map_err(|fault| fault.to_string()),
        Err(fault) if fault.kind() == ErrorKind::NotFound => Ok(UnreadableRepos::new()),
        Err(fault) => Err(fault.to_string()),
    }
}

/// Whether anything was told.
pub(crate) fn tell_unreadable(
    ctx: &mut Ctx<'_>,
    state: &State,
    removing: impl Fn(&Workspace) -> bool + Copy,
    reads: &RepoReads,
) -> bool {
    let before = match held(ctx) {
        Ok(before) => before,
        Err(why) => {
            drop(writeln!(ctx.err, "{FILE} left as it is: {why}"));
            return false;
        }
    };
    let readers = repo_readers(state, removing);
    let (mut next, due) = unreadable_step(&before, &readers, reads, ctx.now_ms);
    let log = journal(ctx);
    let mut acted = false;

    for notice in due {
        let ws = notice.ws.as_str();
        let (id, body) = (notice.id(), notice.prompt());
        let summary = format!("GitHub cannot find {}", notice.slug);
        let once = Once {
            id: &id,
            category: "info",
            priority: 2,
            summary: &summary,
            body: &body,
            sender: ob_inbox::Sender::Watch.key(),
        };

        if push_once(&ctx.env.meta(), ws, &once, &SystemPace) {
            log.note(&Note::done(("watch", "wait"), &summary).ws(ws));
            drop(writeln!(ctx.err, "{ws}: {summary}"));
            if let Some(run) = next.get_mut(&notice.slug) {
                run.told.extend(notice.keys.iter().cloned());
            }
            acted = true;
        } else {
            drop(writeln!(ctx.err, "{ws}: could not write its inbox"));
        }
    }

    if next != before
        && let Err(fault) = ob_fs::write_json(&ctx.env.meta().join(FILE), &next)
    {
        drop(writeln!(ctx.err, "{FILE} not written: {fault}"));
    }

    acted
}
