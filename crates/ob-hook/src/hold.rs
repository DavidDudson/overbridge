//! The hold on a `Stop`: an agent with open tasks or ACs is sent back with the list, at most a few times in a row.
//! An agent on a task branch with no PR and no cleanup mark is asked once to mark it, or nothing ever removes it.

use std::fs;
use std::path::{Path, PathBuf};

use ob_guard::ship_ask::mark_live;
use ob_proto::state::{TASK_BRANCH_PREFIX, Task};
use ob_proto::state_view::{self, Claim, Record, StateError, Workspaces};
use serde_json::Value;

use crate::state::subagents_running;
use crate::util::str_field;

/// The most holds in one chain of automatic continuations.
const CAP: u32 = 3;
/// The most tasks a reason names.
const LISTED: usize = 10;

fn count_file(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.holds"))
}

/// Forget the holds of the chain before: a `Stop` with `stop_hook_active` false starts a new one.
pub(crate) fn reset(meta: &Path, ws: &str) {
    drop(fs::remove_file(count_file(meta, ws)));
}

/// What the hold reads about one `Stop`.
pub(crate) struct Stop<'a> {
    pub(crate) meta: &'a Path,
    /// The folder that holds the workspaces.
    pub(crate) root: &'a Path,
    /// The hold is switched off.
    pub(crate) off: bool,
    pub(crate) ws: &'a str,
    pub(crate) input: &'a Value,
    pub(crate) now: u64,
    /// The pids of the session's background shells.
    pub(crate) background: &'a dyn Fn() -> Vec<u32>,
}

/// Whether a mark says the agent is done, and its repos are still where it said so.
fn marked_done(record: Record<'_>, root: &Path, ws: &str) -> bool {
    let record = record.fields();
    let Some(repos) = record.get("repos").and_then(Value::as_object) else {
        return false;
    };

    ["localReview", "cleanup"].iter().any(|mark| {
        record
            .get(*mark)
            .and_then(|mark| mark.get("heads"))
            .and_then(Value::as_object)
            .is_some_and(|heads| mark_live(heads, repos, root, ws))
    })
}

const UNMARKED_REASON: &str = "This task workspace has no PR and no cleanup mark, so it stays open until it is marked. If your whole task is done and nothing from it ships (tickets filed, audit, chore, spike), write anything only in this chat to a .md file in the scratchpad (scratch reports are saved on removal), then run the `cleanup_mark` tool (`overbridge cleanup mark --reason \"<why>\"`). If it is not done, or the user is to answer or follow up, do not mark it: ask with AskUserQuestion or end the turn. You are asked this once.";

/// Every claim is a task branch with no PR, and nothing marks or parks the workspace.
fn unmarked_task(record: Record<'_>, claims: &[Claim<'_>], ws: &str) -> bool {
    let set_apart = [
        "cleanup",
        "localReview",
        "review",
        "admin",
        "iceboxed",
        "waits",
    ]
    .iter()
    .any(|key| record.has(key));
    let mut branched = claims.iter().filter(|claim| claim.has("branch")).peekable();

    !ws.starts_with('@') && !set_apart && branched.peek().is_some() && branched.all(|claim| {
        !claim.has("pr")
            && matches!(claim.branch(), Ok(Some(branch)) if branch.starts_with(TASK_BRANCH_PREFIX))
    })
}

/// True the first time only; false when that cannot be kept, so it could be asked forever.
fn first_ask(meta: &Path, ws: &str) -> bool {
    let dir = meta.join("agent");

    fs::create_dir_all(&dir).is_ok()
        && fs::File::create_new(dir.join(format!("{ws}.markask"))).is_ok()
}

/// The open tasks of a workspace that is not marked done.
fn open_tasks(record: Record<'_>, stop: &Stop<'_>) -> Option<Vec<Task>> {
    if marked_done(record, stop.root, stop.ws) {
        return None;
    }

    let tasks: Vec<Task> = serde_json::from_value(record.fields().get("tasks")?.clone()).ok()?;
    let open: Vec<Task> = ob_task::open(&tasks).into_iter().cloned().collect();

    (!open.is_empty()).then_some(open)
}

/// Whether a check, background shell or subagent is still out to wake the agent.
fn waiting(stop: &Stop<'_>) -> bool {
    !ob_checkq::wake::read(stop.meta, stop.ws).batches.is_empty()
        || subagents_running(stop.meta, stop.ws, stop.now)
        || !(stop.background)().is_empty()
}

/// Count one more hold; false at the cap, or when the count cannot be kept and so could never reach it.
fn counted(meta: &Path, ws: &str) -> bool {
    let file = count_file(meta, ws);
    let held = fs::read_to_string(&file)
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
        .unwrap_or(0);

    held < CAP
        && fs::create_dir_all(meta.join("agent")).is_ok()
        && fs::write(file, held.saturating_add(1).to_string()).is_ok()
}

fn reason_of(tasks: &[Task]) -> String {
    let mut lines: Vec<String> = tasks
        .iter()
        .take(LISTED)
        .map(|task| format!("#{} {} {}", task.id, task.kind.as_str(), task.title))
        .collect();

    if let Some(more) = tasks.len().checked_sub(LISTED).filter(|more| *more > 0) {
        lines.push(format!("and {more} more"));
    }

    format!(
        "You stopped with open tasks:\n{}\nContinue them. Resolve finished tasks. Resolve a task that cannot continue as `blocked` or `skipped`, with a note. If you are waiting on the user, ask with the AskUserQuestion tool.",
        lines.join("\n")
    )
}

/// Why this `Stop` is refused, when it is.
pub(crate) fn take(stop: &Stop<'_>) -> Option<String> {
    if stop.off || str_field(stop.input, "permission_mode") == Some("plan") {
        return None;
    }

    hold_of(stop).unwrap_or_else(|fault| {
        (!waiting(stop) && counted(stop.meta, stop.ws)).then(|| fault.to_string())
    })
}

/// The hold the workspace's record asks for; no record asks for none.
fn hold_of(stop: &Stop<'_>) -> Result<Option<String>, StateError> {
    let Some(state) = state_view::read(fs::read_to_string(stop.meta.join("state.json")))? else {
        return Ok(None);
    };
    let Some(record) = Workspaces::of(&state)?.record(stop.ws)? else {
        return Ok(None);
    };
    let claims = record.claims()?;

    Ok(open_tasks(record, stop).map_or_else(
        || {
            (unmarked_task(record, &claims, stop.ws)
                && !waiting(stop)
                && first_ask(stop.meta, stop.ws))
            .then(|| UNMARKED_REASON.to_owned())
        },
        |tasks| (!waiting(stop) && counted(stop.meta, stop.ws)).then(|| reason_of(&tasks)),
    ))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn task(id: u64, kind: &str) -> Value {
        json!({"id": id, "title": format!("step {id}"), "kind": kind, "created": "t0"})
    }

    /// A metadata folder whose workspace `w` has `record`.
    fn meta_of(record: &Value) -> tempfile::TempDir {
        let meta = tempfile::tempdir().unwrap();
        let state = json!({"version": 1, "workspaces": {"w": record}});

        fs::write(meta.path().join("state.json"), state.to_string()).unwrap();

        meta
    }

    fn held(meta: &Path, input: &Value, background: &[u32]) -> Option<String> {
        take(&Stop {
            meta,
            root: meta,
            off: false,
            ws: "w",
            input,
            now: 1000,
            background: &|| background.to_vec(),
        })
    }

    #[test]
    fn a_chain_is_held_three_times_and_a_new_chain_starts_over() {
        let meta = meta_of(&json!({"tasks": [task(1, "impl"), task(2, "ac")]}));
        let holds = |meta: &Path| held(meta, &json!({}), &[]).is_some();
        let chain: Vec<bool> = (0..4).map(|_| holds(meta.path())).collect();

        reset(meta.path(), "w");

        assert_eq!(chain, [true, true, true, false]);
        assert_eq!(holds(meta.path()), true);
    }

    #[test]
    fn the_reason_names_the_open_tasks_and_counts_the_rest() {
        let tasks: Vec<Value> = (1..=12).map(|id| task(id, "ac")).collect();
        let meta = meta_of(&json!({"tasks": tasks}));
        let reason = held(meta.path(), &json!({}), &[]).unwrap();

        assert!(reason.starts_with("You stopped with open tasks:\n#1 ac step 1\n"));
        assert!(reason.contains("#10 ac step 10\nand 2 more\nContinue them"));
    }

    #[rstest]
    #[case::no_list(json!({}), json!({}), &[])]
    #[case::plan_mode(json!({"tasks": [task(1, "impl")]}), json!({"permission_mode": "plan"}), &[])]
    #[case::background_shell(json!({"tasks": [task(1, "impl")]}), json!({}), &[7])]
    fn a_stop_that_is_right_is_let_through(
        #[case] record: Value,
        #[case] input: Value,
        #[case] background: &[u32],
    ) {
        let meta = meta_of(&record);

        assert_eq!(held(meta.path(), &input, background), None);
    }

    #[test]
    fn a_damaged_state_holds_the_stop_with_the_reason() {
        let meta = meta_of(&json!({"repos": []}));

        assert_eq!(
            held(meta.path(), &json!({}), &[]),
            Some("state.json: workspaces.w.repos is an array, not a mapping".to_owned())
        );
    }

    #[rstest]
    #[case::task_branch(json!({"repos": {"app": {"branch": "task/audit"}}}), true)]
    #[case::item_branch(json!({"repos": {"app": {"branch": "12-fix"}}}), false)]
    #[case::has_pr(json!({"repos": {"app": {"branch": "task/x", "pr": 3}}}), false)]
    #[case::other_claim(json!({"repos": {"app": {"branch": "task/x"}, "lib": {"branch": "chore/y"}}}), false)]
    #[case::no_claim(json!({"repos": {}}), false)]
    #[case::marked(json!({"repos": {"app": {"branch": "task/x"}}, "cleanup": {"heads": {}}}), false)]
    #[case::review(json!({"repos": {"app": {"branch": "task/x"}}, "review": {}}), false)]
    fn an_unmarked_task_workspace_is_asked_once(#[case] record: Value, #[case] asked: bool) {
        let meta = meta_of(&record);
        let ask = || held(meta.path(), &json!({}), &[]);
        let first = ask();

        reset(meta.path(), "w");

        assert_eq!(
            (
                first.is_some_and(|reason| reason.contains("cleanup_mark")),
                ask()
            ),
            (asked, None)
        );
    }

    #[rstest]
    #[case::review_at_its_commit("localReview", 'a', false)]
    #[case::cleanup_at_its_commit("cleanup", 'a', false)]
    #[case::review_then_new_commit("localReview", 'b', true)]
    fn a_done_mark_counts_only_while_its_commit_is_checked_out(
        #[case] mark: &str,
        #[case] head: char,
        #[case] held_back: bool,
    ) {
        let marked: String = std::iter::repeat_n('a', 40).collect();
        let meta = meta_of(&json!({
            "repos": {"app": {}},
            mark: {"heads": {"app": marked}},
            "tasks": [task(1, "impl")],
        }));
        let worktree = meta.path().join("w/app");

        fs::create_dir_all(worktree.join("gitdir")).unwrap();
        fs::write(worktree.join(".git"), "gitdir: gitdir").unwrap();
        fs::write(
            worktree.join("gitdir/HEAD"),
            std::iter::repeat_n(head, 40).collect::<String>(),
        )
        .unwrap();

        assert_eq!(held(meta.path(), &json!({}), &[]).is_some(), held_back);
    }

    #[test]
    fn the_switch_turns_the_hold_off() {
        let meta = meta_of(&json!({"tasks": [task(1, "impl")]}));
        let reply = take(&Stop {
            meta: meta.path(),
            root: meta.path(),
            off: true,
            ws: "w",
            input: &json!({}),
            now: 1000,
            background: &Vec::new,
        });

        assert_eq!(reply, None);
    }

    #[rstest]
    #[case::queued_check(
        "check-wake/w.json",
        r#"{"batches":[{"id":"b","createdAtMs":1,"entries":[]}]}"#
    )]
    #[case::subagent("agent/w.sub/a1", "")]
    #[case::count_cannot_be_kept("agent/w.holds/x", "")]
    fn a_file_that_says_to_wait_lets_the_stop_through(#[case] path: &str, #[case] text: &str) {
        let meta = meta_of(&json!({"tasks": [task(1, "impl")]}));
        let file = meta.path().join(path);

        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();

        assert_eq!(held(meta.path(), &json!({}), &[]), None);
    }
}
