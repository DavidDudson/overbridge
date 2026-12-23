//! The tabs in the order the sidebar lists and numbers them: the twin of `entries` in `src/sidebar.ts`.
//!
//! The orchestration tabs come first, then every workspace that has a tab, in the multiplexer's tab order within its
//! section: the main list, local review, review environments, then watched ones.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_proto::state::review_approved;
use serde_json::{Map, Value};

use crate::Ctx;
use crate::failure::Failure;
use crate::heads::read_head_sha;
use crate::layout::ORCHESTRATION;
use crate::state::{js_key_order, mapping_or_empty, read_state_value};

/// How long a removal with no worker pid counts as in flight (`REMOVING_GRACE_MS`).
const REMOVING_GRACE_MS: u64 = 30_000;

/// The longest `ps` may take to answer whether a worker lives.
pub(crate) const PS_LIMIT: Duration = Duration::from_secs(5);

type Record = Map<String, Value>;

/// The sections of the sidebar's workspace list, in the order it draws them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Workspaces,
    LocalReview,
    Reviews,
    Watching,
}

const SECTIONS: [Section; 4] = [
    Section::Workspaces,
    Section::LocalReview,
    Section::Reviews,
    Section::Watching,
];

/// The orchestration tabs, which have no number.
#[must_use]
pub(crate) const fn pinned() -> usize {
    ORCHESTRATION.len()
}

/// Whether `pid` is a live, non-zombie process: `/proc` where there is one, else one `ps`.
pub(crate) fn pid_alive(pid: u64) -> bool {
    let stat = Path::new("/proc").join(pid.to_string()).join("stat");

    if let Ok(text) = std::fs::read_to_string(&stat) {
        // the state letter follows the parenthesised command name, which may itself hold parentheses
        return text
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.trim_start().chars().next())
            .is_some_and(|state| state != 'Z');
    }

    if Path::new("/proc/self").exists() {
        return false;
    }
    let Ok(mut running) = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
    else {
        return false;
    };
    let Some(status) = ob_spawn::wait_within(&mut running, PS_LIMIT) else {
        return false;
    };
    let mut text = String::new();

    if let Some(mut out) = running.stdout.take() {
        drop(std::io::Read::read_to_string(&mut out, &mut text));
    }

    status.success() && !text.trim().is_empty() && !text.trim().starts_with('Z')
}

/// Whether the workspace's removal is in flight: its worker lives, or (with no worker) it began under 30 s ago.
pub(crate) fn is_removing(record: &Record, now_ms: u64) -> bool {
    let Some(removing) = record.get("removing").and_then(Value::as_object) else {
        return false;
    };

    removing.get("pid").and_then(Value::as_u64).map_or_else(
        || {
            removing
                .get("since")
                .and_then(Value::as_str)
                .and_then(ob_gh::parse_utc)
                .is_some_and(|since| now_ms.saturating_sub(since) < REMOVING_GRACE_MS)
        },
        pid_alive,
    )
}

/// Whether the local-review mark still describes the workspace: each repo it names is at the recorded commit and has no PR.
pub(crate) fn awaits_local_review(ctx: &Ctx<'_>, name: &str, record: &Record) -> bool {
    let Some(heads) = record
        .get("localReview")
        .and_then(|mark| mark.get("heads"))
        .and_then(Value::as_object)
    else {
        return false;
    };
    let repos = record.get("repos").and_then(Value::as_object);

    !heads.is_empty()
        && heads.iter().all(|(repo, sha)| {
            let claim = repos.and_then(|found| found.get(repo));
            let at = read_head_sha(&ctx.env.root.join(name).join(repo));

            claim.is_some_and(|claim| claim.get("pr").is_none_or(Value::is_null))
                && at.is_some_and(|found| sha.as_str() == Some(&found))
        })
}

/// The workspaces a watch entry names that still hold its branch.
fn watched(ctx: &Ctx<'_>, state: &Value) -> BTreeSet<String> {
    serde_json::from_value::<ob_proto::state::State>(state.clone()).map_or_else(
        |_unreadable| BTreeSet::new(),
        |typed| {
            ob_watch::watched_workspaces(&typed, &|repo, branch| {
                ob_stacks::stack_branches(&ctx.env.root, repo, branch)
            })
        },
    )
}

/// Whether the user already approved the mark on `record`.
pub(crate) fn mark_approved(state: &Value, name: &str, record: &Record) -> bool {
    let at = record
        .get("localReview")
        .and_then(|mark| mark.get("at"))
        .and_then(Value::as_str);

    review_approved(state, name, at)
}

fn section_of(
    ctx: &Ctx<'_>,
    name: &str,
    record: &Record,
    watching: &BTreeSet<String>,
    approved: bool,
) -> Section {
    if record.get("review").is_some_and(|review| !review.is_null()) {
        Section::Reviews
    } else if !approved && awaits_local_review(ctx, name, record) {
        Section::LocalReview
    } else if watching.contains(name) {
        Section::Watching
    } else {
        Section::Workspaces
    }
}

/// Every tab the sidebar lists, in its order; `tabs` is the multiplexer's own order.
pub(crate) fn sidebar_tabs(ctx: &Ctx<'_>, tabs: &[String]) -> Result<Vec<String>, Failure> {
    let state = read_state_value(ctx)?;
    let all = state
        .as_ref()
        .and_then(|root| root.get("workspaces"))
        .and_then(Value::as_object);
    let mut names: Vec<&String> = all.map_or_else(Vec::new, js_key_order);

    names.sort_by(|left, right| ob_cli::natural::compare(left, right));
    let watching = state
        .as_ref()
        .map_or_else(BTreeSet::new, |root| watched(ctx, root));
    let rank = |name: &String| {
        tabs.iter()
            .position(|tab| tab == name)
            .unwrap_or(tabs.len())
    };
    let mut shown: Vec<(&String, Section)> = Vec::new();

    for name in names {
        let record = mapping_or_empty(all.and_then(|found| found.get(name)));

        if record.contains_key("iceboxed") || is_removing(&record, ctx.now_ms) {
            continue;
        }
        let approved = state
            .as_ref()
            .is_some_and(|root| mark_approved(root, name, &record));

        shown.push((name, section_of(ctx, name, &record, &watching, approved)));
    }
    shown.sort_by_key(|(name, _)| rank(name));

    let mut list: Vec<String> = ORCHESTRATION
        .iter()
        .map(|(tab, _pane)| (*tab).to_owned())
        .collect();

    for section in SECTIONS {
        list.extend(
            shown
                .iter()
                .filter(|(_, found)| *found == section)
                .map(|(name, _)| (*name).clone()),
        );
    }

    Ok(list)
}
