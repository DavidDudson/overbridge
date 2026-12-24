//! The hold on a `Stop`: an agent with open tasks or ACs is sent back with the list, a few times in a row at most.

use std::fs;
use std::path::{Path, PathBuf};

use ob_guard::ship_ask::mark_live;
use ob_proto::state::Task;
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
fn marked_done(record: &Value, root: &Path, ws: &str) -> bool {
    let Some(repos) = record.get("repos").and_then(Value::as_object) else {
        return false;
    };

    ["localReview", "cleanup"].iter().any(|mark| {
        record
            .get(mark)
            .and_then(|mark| mark.get("heads"))
            .and_then(Value::as_object)
            .is_some_and(|heads| mark_live(heads, repos, root, ws))
    })
}

/// The open tasks of the workspace, unless it is marked done. A state that cannot be read holds nothing.
fn open_tasks(stop: &Stop<'_>) -> Option<Vec<Task>> {
    let state: Value =
        serde_json::from_slice(&fs::read(stop.meta.join("state.json")).ok()?).ok()?;
    let record = state.get("workspaces")?.get(stop.ws)?;

    if marked_done(record, stop.root, stop.ws) {
        return None;
    }

    let tasks: Vec<Task> = serde_json::from_value(record.get("tasks")?.clone()).ok()?;
    let open: Vec<Task> = ob_task::open(&tasks).into_iter().cloned().collect();

    (!open.is_empty()).then_some(open)
}

/// Whether the agent ended its turn to be woken: a check, a background shell or a subagent is still out.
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

    let tasks = open_tasks(stop)?;

    (!waiting(stop) && counted(stop.meta, stop.ws)).then(|| reason_of(&tasks))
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
