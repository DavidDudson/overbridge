//! What `status` reads beside the claims of a workspace: a removal in flight, the cleanup mark, the open proposals and
//! the label of a block.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_armada::{Armada, Limits, Stacking, Status, chain, focus_stuck};
use ob_proto::state::{Standing, record_standing};
use serde_json::{Map, Value};

/// How long a removal with no worker pid counts as in flight.
const REMOVING_GRACE_MS: u64 = 30_000;

/// The `kind` values of a stored proposal.
const KINDS: [&str; 7] = [
    "rules", "docs", "markdown", "comments", "code", "other", "reply",
];

/// The `status` values of a stored proposal.
const STATUSES: [&str; 5] = ["pending", "approved", "denied", "changed", "edited"];

/// What one workspace adds to each of its rows.
pub(crate) struct Facts {
    pub(crate) removing: bool,
    pub(crate) cleanup: Option<String>,
    /// The cause of the sweep's `markedForRemoval`, while the workspace waits to be removed.
    pub(crate) marked: Option<String>,
    pub(crate) proposals: u64,
    pub(crate) lsp: bool,
    /// The workspace's registered waits, as state holds them.
    pub(crate) waits: Option<Value>,
}

/// The facts of workspace `ws` under `root`, whose state record is `work`.
pub(crate) fn of(root: &Path, ws: &str, work: &Map<String, Value>) -> Facts {
    Facts {
        waits: work
            .get("waits")
            .filter(|waits| waits.as_array().is_some_and(|list| !list.is_empty()))
            .cloned(),
        removing: removing(work, now_ms(), pid_alive),
        cleanup: cleanup(root, ws, work),
        marked: work
            .get("markedForRemoval")
            .and_then(|mark| mark.get("cause"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        proposals: open_proposals(&root.join(".overbridge"), ws),
        lsp: work.get("lsp").is_some_and(truthy),
    }
}

/// JavaScript truthiness of a state value.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(count) => count.as_f64().is_some_and(|count| count != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0))
}

/// Whether the worker lives, or (with no worker pid) the removal began under 30 s ago.
fn removing(work: &Map<String, Value>, now: u64, alive: impl FnOnce(u64) -> bool) -> bool {
    let Some(mark) = work.get("removing").filter(|mark| truthy(mark)) else {
        return false;
    };

    if let Some(pid) = mark.get("pid").and_then(Value::as_u64) {
        return alive(pid);
    }

    mark.get("since")
        .and_then(Value::as_str)
        .and_then(|since| since.parse::<jiff::Timestamp>().ok())
        .and_then(|since| u64::try_from(since.as_millisecond()).ok())
        .is_some_and(|since| now.saturating_sub(since) < REMOVING_GRACE_MS)
}

fn pid_alive(pid: u64) -> bool {
    u32::try_from(pid).is_ok_and(ob_fs::liveness::pid_alive)
}

/// The cleanup line of the workspace when its mark is live: every repo it names is still at the recorded commit and holds no PR.
fn cleanup(root: &Path, ws: &str, work: &Map<String, Value>) -> Option<String> {
    let mark = work.get("cleanup")?.as_object()?;
    let repos = work.get("repos").and_then(Value::as_object);
    let heads = mark
        .get("heads")?
        .as_object()
        .filter(|named| !named.is_empty() || repos.is_some_and(Map::is_empty))?;
    let live = heads.iter().all(|(repo, sha)| {
        repos
            .and_then(|claims| claims.get(repo))
            .is_some_and(|claim| {
                claim.get("pr").is_none()
                    && read_head_sha(&root.join(ws).join(repo)).as_deref() == sha.as_str()
            })
    });

    if !live {
        return None;
    }
    let reason = mark
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let items: Vec<&str> = mark
        .get("items")
        .and_then(Value::as_array)
        .map_or_default(|listed| listed.iter().filter_map(Value::as_str).collect());

    Some(if items.is_empty() {
        reason.to_owned()
    } else {
        format!("{reason} (filed {})", items.join(", "))
    })
}

/// A commit id: 40 to 64 lower-case hex digits.
fn is_sha(text: &str) -> bool {
    (40..=64).contains(&text.len())
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// HEAD of the worktree at `worktree` from its git files, with no process: a detached HEAD holds
/// the id, an attached one a ref (loose, else packed). None when anything is unreadable, which reads as moved.
fn read_head_sha(worktree: &Path) -> Option<String> {
    let pointer = std::fs::read_to_string(worktree.join(".git")).ok()?;
    let gitdir = worktree.join(pointer.strip_prefix("gitdir:").unwrap_or(&pointer).trim());
    let head = std::fs::read_to_string(gitdir.join("HEAD")).ok()?;
    let head = head.trim();

    if is_sha(head) {
        return Some(head.to_owned());
    }
    let reference = head.strip_prefix("ref: ").filter(|name| !name.is_empty())?;
    let common = match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(text) => gitdir.join(text.trim()),
        Err(_) => gitdir,
    };
    let loose = common.join(reference);

    if loose.exists() {
        let sha = std::fs::read_to_string(&loose).ok()?;

        return Some(sha.trim().to_owned()).filter(|text| is_sha(text));
    }
    let packed = std::fs::read_to_string(common.join("packed-refs")).ok()?;
    let line = packed.lines().find(|line| {
        line.strip_suffix(reference)
            .is_some_and(|front| front.ends_with(' '))
    })?;

    line.split(' ')
        .next()
        .map(str::to_owned)
        .filter(|text| is_sha(text))
}

/// The stored proposals still `pending` or `changed`. A missing or odd file holds none.
fn open_proposals(meta: &Path, ws: &str) -> u64 {
    let batch = std::fs::read_to_string(meta.join("propose").join(format!("{ws}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let Some(listed) = batch
        .as_ref()
        .filter(|batch| batch.get("v").and_then(Value::as_f64) == Some(1.0))
        .and_then(|batch| batch.get("proposals"))
        .and_then(Value::as_array)
    else {
        return 0;
    };
    let count = listed
        .iter()
        .filter(|item| {
            is_proposal(item) && matches!(text(item, "status"), Some("pending" | "changed"))
        })
        .count();

    u64::try_from(count).unwrap_or(0)
}

fn text<'a>(item: &'a Value, key: &str) -> Option<&'a str> {
    item.get(key).and_then(Value::as_str)
}

/// Every field present with the right type, `kind` and `status` known.
fn is_proposal(item: &Value) -> bool {
    let number = |key: &str| {
        item.get(key)
            .and_then(Value::as_f64)
            .is_some_and(f64::is_finite)
    };

    number("id")
        && number("rev")
        && ["dir", "file", "why", "diff"]
            .iter()
            .all(|key| text(item, key).is_some())
        && text(item, "kind").is_some_and(|kind| KINDS.contains(&kind))
        && text(item, "status").is_some_and(|status| STATUSES.contains(&status))
}

/// What each wait names, and since when: `waits on pr-merged acme/app#4 since 2026-01-01T00:00:00Z`.
pub(crate) fn waits_line(waits: &Value) -> String {
    let text = |wait: &Value, key: &str| wait.get(key).and_then(Value::as_str).map(str::to_owned);
    let count = |wait: &Value, key: &str| wait.get(key).and_then(Value::as_u64);
    let named = |wait: &Value| {
        let target = match (text(wait, "slug"), count(wait, "number")) {
            (Some(slug), Some(number)) => Some(format!("{slug}#{number}")),
            _ => text(wait, "repo")
                .or_else(|| count(wait, "at").map(ob_time::iso_text))
                .or_else(|| {
                    let minutes = count(wait, "window")?.div_ceil(60_000);

                    Some(format!("{}%/{minutes}m", count(wait, "percent")?))
                }),
        };
        let kind = text(wait, "kind").unwrap_or_default();
        let target = match (target, text(wait, "workflow"), text(wait, "branch")) {
            (Some(repo), Some(workflow), Some(branch)) => {
                Some(format!("{repo}/{workflow}@{branch}"))
            }
            (target, ..) => target,
        };

        target.map_or_else(|| kind.clone(), |target| format!("{kind} {target}"))
    };
    let all = waits.as_array().map_or_default(Vec::as_slice);
    let since = all.first().and_then(|wait| text(wait, "since"));

    format!(
        "waits on {} since {}",
        all.iter().map(named).collect::<Vec<_>>().join(", "),
        since.unwrap_or_default()
    )
}

/// The reason of an icebox record, or the block it names.
pub(crate) fn icebox_label(meta: &Path, record: &Map<String, Value>) -> String {
    let blocked = record.get("blocked").filter(|blocked| truthy(blocked));
    let reason = match record.get("reason") {
        None | Some(Value::Null) => if blocked.is_some() {
            "blocked"
        } else {
            "frozen"
        }
        .to_owned(),
        Some(row) => row.as_str().unwrap_or_default().to_owned(),
    };

    match blocked {
        Some(blocked) if reason == "blocked" => {
            armada_label(meta, blocked).unwrap_or_else(|| blocked_label(blocked))
        }
        _ => reason,
    }
}

/// Whether a held or waiting workspace resumes by itself; None for any other. An expired login pauses a workspace
/// that nothing holds.
pub(crate) fn standing(
    meta: &Path,
    ws: &str,
    work: &Map<String, Value>,
    logged_out: bool,
) -> Option<&'static str> {
    let held = work.get("iceboxed").is_some_and(|row| !row.is_null());

    if logged_out && !held {
        return Some(Standing::Paused.word());
    }

    // an open tab is held only at rest: a registered wait does not stop a working agent
    if !held && !at_rest(meta, ws) {
        return None;
    }

    record_standing(work, |armada| ob_fs::armada_items(meta, armada)).map(Standing::word)
}

fn at_rest(meta: &Path, ws: &str) -> bool {
    let now = Duration::from_millis(now_ms()).as_secs_f64() * 1000.0;

    ob_fs::liveness::turn_over(meta, ws, now, &ob_fs::liveness::pid_alive)
}

/// The armada item a block waits on, or that it has landed and the item only waits to be thawed. None for another
/// block.
fn armada_label(meta: &Path, blocked: &Value) -> Option<String> {
    let name = text(blocked, "armada")?;
    let on = text(blocked, "onItem")?;
    let path = meta.join("armada").join(format!("{name}.json"));
    let armada = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Armada>(&bytes).ok());
    let told = armada
        .as_ref()
        .zip(text(blocked, "item"))
        .and_then(|(armada, item)| armada_wait(armada, item, on));

    Some(told.unwrap_or_else(|| format!("blocked on {on} in armada {name}")))
}

/// What `armada` says of `item` (`repo#id`), blocked on `on`: an item it comes after that has not landed, else that
/// `on` has landed. None when the file says neither.
fn armada_wait(armada: &Armada, item: &str, on: &str) -> Option<String> {
    let row = armada.item(item)?;
    let open = || {
        row.after
            .iter()
            .filter_map(|after| armada.item(after))
            .filter(|blocker| !blocker.status.landed())
    };
    // one with a PR up may be built on, so one without names the hold better
    let holds = open()
        .find(|blocker| blocker.status != Status::PrOpen)
        .or_else(|| open().next());

    if let Some(blocker) = holds {
        return Some(format!(
            "blocked on {} in armada {}",
            blocker.key(),
            armada.name
        ));
    }
    // `armada drop` takes an item out of every `after`, so only a listed one is known to have landed
    let landed = armada
        .item(on)
        .is_some_and(|blocker| blocker.status.landed());

    if row.status != Status::Pending || armada.paused || !landed {
        return None;
    }
    let focus = chain(armada);
    // only a stuck focus asks for the limits, and a repo's own stacking is not read here
    let limits = Limits {
        max_parallel: usize::MAX,
        open: usize::MAX,
        now_ms: now_ms(),
        freezes: false,
        repo: &|_| (Stacking::GhStack, 0),
        class: &|_| 0,
    };
    let outside_focus =
        !focus.is_empty() && !focus.contains(item) && focus_stuck(armada, limits).is_none();
    let backing_off = row.retry_at.is_some_and(|at| at > limits.now_ms);
    let wait = if outside_focus || backing_off {
        "to be thawed"
    } else {
        "for a free slot"
    };

    Some(format!("{on} landed, waiting {wait}"))
}

/// What a blocked workspace waits on, or that its blocker went without merging.
fn blocked_label(blocked: &Value) -> String {
    let pr_blocker = blocked.get("onPr").filter(|waits| truthy(waits));
    let waits = pr_blocker.or_else(|| blocked.get("on"));
    let gone = blocked.get("gone").is_some_and(truthy);

    if gone {
        let removed = || {
            format!(
                "blocker {} removed, not merged",
                waits.and_then(|on| text(on, "ws")).unwrap_or_default()
            )
        };

        return pr_blocker.map_or_else(removed, |waits| {
            format!("blocker {} closed, not merged", describe_blocker(waits))
        });
    }

    format!("blocked on {}", waits.map_or_default(describe_blocker))
}

/// `slug#pr` for a PR, `ws (repo:branch #pr)` for a workspace.
fn describe_blocker(blocker: &Value) -> String {
    if blocker.get("ws").is_none() {
        let pr = blocker.get("pr").map_or_default(js_number);

        return format!("{}#{pr}", text(blocker, "slug").unwrap_or_default());
    }
    let ws = text(blocker, "ws").unwrap_or_default();
    let Some(branch) = text(blocker, "branch").filter(|branch| !branch.is_empty()) else {
        return ws.to_owned();
    };
    let repo = text(blocker, "repo")
        .filter(|repo| !repo.is_empty())
        .map_or_default(|repo| format!("{repo}:"));
    let pr = blocker
        .get("pr")
        .filter(|pr| truthy(pr))
        .map_or_default(|pr| format!(" #{}", js_number(pr)));

    format!("{ws} ({repo}{branch}{pr})")
}

/// A number or string as JavaScript prints it in a template.
fn js_number(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
            value.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_waiting_workspace_names_each_target_and_since_when() {
        let waits = serde_json::json!([
            {"kind": "pr-merged", "since": "2026-01-01T00:00:00Z", "slug": "o/r", "number": 4},
            {"kind": "cpu-below", "since": "2026-01-01T00:00:00Z", "percent": 50, "window": 600_000},
            {"kind": "main-passes", "since": "2026-01-01T00:00:00Z", "repo": "app"}
        ]);

        assert_eq!(
            waits_line(&waits),
            "waits on pr-merged o/r#4, cpu-below 50%/10m, main-passes app since 2026-01-01T00:00:00Z"
        );
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    fn record(value: &Value) -> &Map<String, Value> {
        value.as_object().unwrap()
    }

    #[rstest]
    #[case::no_mark(json!({}), 0, false, false)]
    #[case::worker_alive(json!({"removing": {"pid": 7, "since": "2026-01-01T00:00:00.000Z"}}), 0, true, true)]
    #[case::worker_dead(json!({"removing": {"pid": 7, "since": "2026-01-01T00:00:00.000Z"}}), 0, false, false)]
    #[case::young_without_a_worker(json!({"removing": {"since": "2026-01-01T00:00:10.000Z"}}), 1_767_225_620_000, false, true)]
    #[case::old_without_a_worker(json!({"removing": {"since": "2026-01-01T00:00:00.000Z"}}), 1_767_225_631_000, true, false)]
    fn a_removal_counts_while_its_worker_lives_or_it_is_young(
        #[case] work: Value,
        #[case] now: u64,
        #[case] alive: bool,
        #[case] want: bool,
    ) {
        assert_eq!(removing(record(&work), now, |_| alive), want);
    }

    #[test]
    fn a_cleanup_mark_is_live_only_while_every_repo_is_at_its_commit_with_no_pr() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("w/app");
        std::fs::create_dir_all(tree.join("git")).unwrap();
        std::fs::write(tree.join(".git"), "gitdir: git\n").unwrap();
        std::fs::write(tree.join("git/HEAD"), format!("{SHA}\n")).unwrap();
        let mark =
            json!({"reason": "split", "items": ["#1", "#2"], "at": "t", "heads": {"app": SHA}});
        let live = json!({"repos": {"app": {"branch": "b"}}, "cleanup": mark});
        let moved = json!({"repos": {"app": {"branch": "b"}}, "cleanup": {"reason": "r", "at": "t", "heads": {"app": "f".repeat(40)}}});
        let with_pr = json!({"repos": {"app": {"branch": "b", "pr": 3}}, "cleanup": mark});
        let unnamed = json!({"repos": {}, "cleanup": mark});

        assert_eq!(
            [&live, &moved, &with_pr, &unnamed].map(|work| cleanup(dir.path(), "w", record(work))),
            [Some("split (filed #1, #2)".to_owned()), None, None, None]
        );
        let filed = json!({"reason": "filed", "at": "t", "heads": {}});
        let bare = json!({"repos": {}, "cleanup": filed});
        let added = json!({"repos": {"app": {}}, "cleanup": filed});

        assert_eq!(
            [&bare, &added].map(|work| cleanup(dir.path(), "w", record(work))),
            [Some("filed".to_owned()), None]
        );
    }

    #[rstest]
    #[case::still_open(json!({}), "running", json!({}), "blocked on app#7 in armada night")]
    #[case::landed(json!({}), "merged", json!({}), "app#7 landed, waiting for a free slot")]
    #[case::closed_with_no_pr(json!({}), "dropped", json!({}), "app#7 landed, waiting for a free slot")]
    #[case::paused_armada(json!({"paused": true}), "merged", json!({}), "blocked on app#7 in armada night")]
    #[case::stalled_itself(json!({}), "merged", json!({"status": "stalled"}), "blocked on app#7 in armada night")]
    #[case::another_still_open(json!({}), "merged", json!({"after": ["app#6", "app#7"]}), "blocked on app#6 in armada night")]
    #[case::focused_elsewhere(json!({"focus": "app#6"}), "merged", json!({}), "app#7 landed, waiting to be thawed")]
    #[case::focus_landed(json!({"focus": "app#7"}), "merged", json!({}), "app#7 landed, waiting for a free slot")]
    #[case::in_the_focus_chain(json!({"focus": "app#8"}), "merged", json!({}), "app#7 landed, waiting for a free slot")]
    #[case::focus_stuck(json!({"focus": "app#5"}), "merged", json!({}), "app#7 landed, waiting for a free slot")]
    #[case::one_with_no_pr_named_first(json!({}), "merged", json!({"after": ["app#4", "app#6", "app#7"]}), "blocked on app#6 in armada night")]
    #[case::start_backing_off(json!({}), "merged", json!({"retry_at": u64::MAX}), "app#7 landed, waiting to be thawed")]
    fn an_armada_block_names_what_still_holds_the_item(
        #[case] extra: Value,
        #[case] blocker: &str,
        #[case] held: Value,
        #[case] want: &str,
    ) {
        let meta = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(meta.path().join("armada")).unwrap();
        let mut item = json!({"repo": "app", "id": "8", "status": "pending", "after": ["app#7"]});
        item.as_object_mut()
            .unwrap()
            .extend(held.as_object().unwrap().clone());
        let mut armada = json!({"name": "night", "items": [
            {"repo": "app", "id": "4", "status": "pr-open"},
            {"repo": "app", "id": "5", "status": "stalled"},
            {"repo": "app", "id": "6", "status": "running"},
            {"repo": "app", "id": "7", "status": blocker},
            item
        ]});
        armada
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        std::fs::write(meta.path().join("armada/night.json"), armada.to_string()).unwrap();
        let work = json!({"reason": "blocked", "blocked": {"armada": "night", "item": "app#8", "onItem": "app#7"}});

        assert_eq!(icebox_label(meta.path(), record(&work)), want);
    }

    #[test]
    fn a_blocker_taken_out_of_the_armada_is_not_called_landed() {
        let armada: Armada = serde_json::from_value(json!({"name": "night", "items": [
            {"repo": "app", "id": "8", "status": "pending", "after": []}
        ]}))
        .unwrap();

        assert_eq!(armada_wait(&armada, "app#8", "app#7"), None);
    }

    #[rstest]
    #[case::stalled_item(json!({"iceboxed": {"since": "t", "reason": "blocked", "blocked": {"armada": "night", "onItem": "app#7"}}}), false, Some("iceboxed"))]
    #[case::item_dropped(json!({"iceboxed": {"since": "t", "reason": "blocked", "blocked": {"armada": "night", "onItem": "app#9"}}}), false, Some("iceboxed"))]
    #[case::live_item(json!({"iceboxed": {"since": "t", "reason": "blocked", "blocked": {"armada": "night", "onItem": "app#8"}}}), false, Some("paused"))]
    #[case::logged_out(json!({"repos": {}}), true, Some("paused"))]
    #[case::logged_out_and_held_by_hand(json!({"iceboxed": {"since": "t"}}), true, Some("iceboxed"))]
    #[case::running(json!({"repos": {}}), false, None)]
    #[case::waiting_at_rest(json!({"waits": [{"kind": "after", "since": "t"}]}), false, Some("paused"))]
    fn a_standing_reads_the_armada_and_the_login(
        #[case] work: Value,
        #[case] logged_out: bool,
        #[case] want: Option<&str>,
    ) {
        let meta = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(meta.path().join("armada")).unwrap();
        std::fs::write(
            meta.path().join("armada/night.json"),
            r#"{"items":[{"repo":"app","id":"7","status":"stalled"},{"repo":"app","id":"8","status":"running"}]}"#,
        )
        .unwrap();

        assert_eq!(standing(meta.path(), "w", record(&work), logged_out), want);
    }

    #[test]
    fn a_working_agent_with_a_wait_is_not_paused() {
        let meta = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(meta.path().join("agent")).unwrap();
        std::fs::write(meta.path().join("agent/w.json"), r#"{"state":"busy"}"#).unwrap();
        let work = json!({"waits": [{"kind": "after", "since": "t"}]});

        assert_eq!(standing(meta.path(), "w", record(&work), false), None);
    }

    #[test]
    fn only_pending_and_changed_proposals_are_open() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        std::fs::create_dir_all(meta.join("propose")).unwrap();
        let one = |status: &str| json!({"id": 1, "dir": "d", "file": "f", "kind": "docs", "why": "w", "diff": "x", "status": status, "rev": 1});
        let batch = json!({"v": 1, "proposals": [one("pending"), one("changed"), one("approved"), {"id": 2}]});
        std::fs::write(meta.join("propose/w.json"), batch.to_string()).unwrap();
        std::fs::write(meta.join("propose/odd.json"), "{").unwrap();

        assert_eq!(
            ["w", "odd", "none"].map(|ws| open_proposals(&meta, ws)),
            [2, 0, 0]
        );
    }
}
