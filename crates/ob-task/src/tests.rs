use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

/// 2 waits on 1 and 3 waits on 2.
fn chain() -> Vec<Task> {
    let mut tasks = Vec::new();

    for after in [&[][..], &[1], &[2]] {
        let new = New {
            title: "step",
            kind: TaskKind::Impl,
            after,
        };
        add(&mut tasks, &new, "t0").expect("add");
    }

    tasks
}

type Change = fn(&mut Vec<Task>) -> Result<(), Refusal>;

#[rstest]
#[case::unknown(|tasks: &mut Vec<Task>| start(tasks, 9, "t1"), Refusal::Unknown(9))]
#[case::unknown_dependency(|tasks: &mut Vec<Task>| dep(tasks, 1, 9), Refusal::Unknown(9))]
#[case::on_itself(|tasks: &mut Vec<Task>| dep(tasks, 2, 2), Refusal::OnItself(2))]
#[case::cycle(|tasks: &mut Vec<Task>| dep(tasks, 1, 3), Refusal::Cycle { id: 1, on: 3 })]
#[case::waiting(|tasks: &mut Vec<Task>| start(tasks, 2, "t1"), Refusal::Waiting { id: 2, on: vec![1] })]
#[case::no_note(|tasks: &mut Vec<Task>| resolve(tasks, 1, TaskResult::Failed, Some(" "), "t1"), Refusal::NoNote("failed".into()))]
#[case::done_too_early(|tasks: &mut Vec<Task>| resolve(tasks, 2, TaskResult::Done, None, "t1"), Refusal::Waiting { id: 2, on: vec![1] })]
#[case::no_title(
    |tasks: &mut Vec<Task>| add(tasks, &New { title: "  ", kind: TaskKind::Ack, after: &[] }, "t1").map(drop),
    Refusal::NoTitle
)]
fn a_refused_change_leaves_the_list_alone(#[case] change: Change, #[case] why: Refusal) {
    let mut tasks = chain();

    assert_eq!(change(&mut tasks), Err(why));
    assert_eq!(tasks, chain());
}

#[rstest]
#[case::done(TaskResult::Done, true)]
#[case::obsolete(TaskResult::Obsolete, true)]
#[case::skipped(TaskResult::Skipped, true)]
#[case::blocked(TaskResult::Blocked, false)]
#[case::failed(TaskResult::Failed, false)]
fn only_a_met_dependency_lets_the_next_task_start(
    #[case] result: TaskResult,
    #[case] starts: bool,
) {
    let mut tasks = chain();
    resolve(&mut tasks, 1, result, Some("why"), "t1").expect("resolve");

    assert_eq!(start(&mut tasks, 2, "t2").is_ok(), starts);
}

#[test]
fn a_title_is_kept_on_one_line() {
    let mut tasks = Vec::new();
    let new = New {
        title: "ship\n2\tdone\n",
        kind: TaskKind::Impl,
        after: &[],
    };

    add(&mut tasks, &new, "t0").expect("add");

    assert_eq!(tasks[0].title, "ship 2 done");
}

#[test]
fn starting_a_resolved_task_reopens_it() {
    let mut tasks = chain();
    resolve(&mut tasks, 1, TaskResult::Done, None, "t1").expect("resolve");

    start(&mut tasks, 1, "t2").expect("start");

    assert_eq!(
        (tasks[0].resolution.clone(), tasks[0].started_at.as_deref()),
        (None, Some("t2"))
    );
}

#[test]
fn status_splits_left_blocked_and_criteria() {
    let mut tasks = Vec::new();

    for (title, kind, after) in [
        ("done", TaskKind::Commit, &[][..]),
        ("failed", TaskKind::Ci, &[]),
        ("stuck", TaskKind::Conflict, &[]),
        ("waits", TaskKind::Impl, &[1, 2]),
        ("met", TaskKind::Ac, &[]),
        ("dropped", TaskKind::Ac, &[]),
        ("unmet", TaskKind::Ac, &[]),
    ] {
        add(&mut tasks, &New { title, kind, after }, "t0").expect("add");
    }
    for (id, result, note) in [
        (1, TaskResult::Done, None),
        (2, TaskResult::Failed, Some("red")),
        (3, TaskResult::Blocked, Some("no access")),
        (5, TaskResult::Done, None),
        (6, TaskResult::Obsolete, Some("cut")),
        (7, TaskResult::Blocked, Some("later")),
    ] {
        resolve(&mut tasks, id, result, note, "t1").expect("resolve");
    }

    let want: TaskStatus = serde_json::from_str(
        r#"{"ws":"w",
            "left":[
              {"id":2,"title":"failed","kind":"ci","started":false,"failed":true,"waitingOn":[]},
              {"id":4,"title":"waits","kind":"impl","started":false,"failed":false,"waitingOn":[2]}],
            "blocked":[{"id":3,"title":"stuck","kind":"conflict","note":"no access"}],
            "acs":{
              "met":[{"id":5,"title":"met","kind":"ac"}],
              "skipped":[{"id":6,"title":"dropped","kind":"ac","note":"cut"}],
              "open":[{"id":7,"title":"unmet","kind":"ac","note":"later"}]}}"#,
    )
    .expect("status");

    assert_eq!(status("w", &tasks), want);
}

#[test]
fn rows_keep_every_task_in_order_and_count_done_like_the_heading() {
    let mut tasks = Vec::new();

    for (title, kind) in [
        ("shipped", TaskKind::Impl),
        ("dropped", TaskKind::Commit),
        ("open", TaskKind::Ci),
        ("met", TaskKind::Ac),
    ] {
        let new = New {
            title,
            kind,
            after: &[],
        };

        add(&mut tasks, &new, "t0").expect("add");
    }
    start(&mut tasks, 1, "t1").expect("start");
    for (id, result, note) in [
        (1, TaskResult::Done, None),
        (2, TaskResult::Skipped, Some("cut")),
        (4, TaskResult::Done, None),
    ] {
        resolve(&mut tasks, id, result, note, "t2").expect("resolve");
    }
    let want: Vec<TaskRow> = serde_json::from_str(
        r#"[
            {"id":1,"title":"shipped","kind":"impl","result":"done","startedAt":"t1"},
            {"id":2,"title":"dropped","kind":"commit","result":"skipped","note":"cut"},
            {"id":3,"title":"open","kind":"ci"},
            {"id":4,"title":"met","kind":"ac","result":"done"}]"#,
    )
    .expect("rows");
    let got = rows(&tasks);
    let done = got
        .iter()
        .filter(|row| row.kind != ob_proto::gui::TaskKind::Ac)
        .filter(|row| row.result == Some(ob_proto::gui::TaskResult::Done))
        .count();
    let stored: Vec<Value> = tasks
        .iter()
        .map(|task| serde_json::to_value(task).expect("row"))
        .collect();

    assert_eq!(got, want);
    assert_eq!((done, done_of(&stored)), (1, Some(1)));
}

#[rstest]
#[case::unresolved(None, &[1, 2, 3])]
#[case::done(Some(TaskResult::Done), &[2, 3])]
#[case::skipped(Some(TaskResult::Skipped), &[2, 3])]
#[case::obsolete(Some(TaskResult::Obsolete), &[2, 3])]
#[case::failed(Some(TaskResult::Failed), &[1, 2, 3])]
#[case::blocked_holds_back_what_waits_on_it(Some(TaskResult::Blocked), &[])]
fn open_tasks_after_the_first_resolves(#[case] result: Option<TaskResult>, #[case] want: &[u64]) {
    let mut tasks = chain();

    if let Some(result) = result {
        resolve(&mut tasks, 1, result, Some("why"), "t1").expect("resolve");
    }

    let ids: Vec<u64> = open(&tasks).iter().map(|task| task.id).collect();

    assert_eq!(ids, want);
}

#[test]
fn a_met_task_frees_what_follows_it_from_a_blocked_one() {
    let mut tasks = chain();

    resolve(&mut tasks, 1, TaskResult::Blocked, Some("why"), "t1").expect("resolve");
    resolve(&mut tasks, 2, TaskResult::Skipped, Some("why"), "t1").expect("resolve");

    let ids: Vec<u64> = open(&tasks).iter().map(|task| task.id).collect();

    assert_eq!(ids, [3]);
}

fn row(id: u64, kind: &str, result: Option<&str>) -> Value {
    let mut row = serde_json::json!({ "id": id, "title": "t", "kind": kind, "created": "t0" });
    if let Some(result) = result {
        row["resolution"] = serde_json::json!({ "result": result, "at": "t1" });
    }
    row
}

#[rstest]
#[case::no_tasks(vec![], None)]
#[case::unreadable_only(vec![serde_json::json!({ "id": "x" })], None)]
#[case::every_part(
    vec![
        row(1, "task", None),
        row(2, "task", Some("blocked")),
        row(3, "task", Some("done")),
        row(4, "ac", Some("done")),
        row(5, "ac", None),
        row(6, "ac", Some("skipped")),
    ],
    Some("1 left · 1 blocked · AC 1/2")
)]
#[case::all_finished(vec![row(1, "task", Some("done")), row(2, "ac", Some("skipped"))], Some(""))]
fn counts_read_as_one_line(#[case] rows: Vec<Value>, #[case] want: Option<&str>) {
    let got = counts_of(&rows).map(|counts| counts_text(&counts));

    assert_eq!(got.as_deref(), want);
}

#[rstest]
#[case::no_tasks(vec![], None)]
#[case::unreadable_only(vec![serde_json::json!({ "id": "x" })], None)]
#[case::only_done_tasks_count(
    vec![
        row(1, "task", None),
        row(2, "task", Some("done")),
        row(3, "commit", Some("done")),
        row(4, "task", Some("skipped")),
        row(5, "task", Some("obsolete")),
        row(6, "task", Some("blocked")),
        row(7, "ac", Some("done")),
    ],
    Some(2)
)]
fn done_tasks_leave_out_criteria_and_dropped_ones(
    #[case] rows: Vec<Value>,
    #[case] want: Option<u64>,
) {
    assert_eq!(done_of(&rows), want);
}

#[rstest]
#[case::open(None, true)]
#[case::done(Some(TaskResult::Done), true)]
#[case::failed(Some(TaskResult::Failed), false)]
#[case::blocked(Some(TaskResult::Blocked), false)]
#[case::skipped(Some(TaskResult::Skipped), false)]
#[case::obsolete(Some(TaskResult::Obsolete), false)]
fn a_raised_source_keeps_one_task_and_reopens_only_a_done_one(
    #[case] resolved_as: Option<TaskResult>,
    #[case] open: bool,
) {
    let new = New {
        title: "fix CI",
        kind: TaskKind::Ci,
        after: &[],
    };
    let mut tasks = Vec::new();

    assert_eq!(raise(&mut tasks, "ci:o/r#1", &new, "t0"), Ok(1));
    if let Some(result) = resolved_as {
        assert_eq!(resolve(&mut tasks, 1, result, Some("why"), "t1"), Ok(()));
    }
    assert_eq!(raise(&mut tasks, "ci:o/r#1", &new, "t2"), Ok(1));

    assert_eq!(
        tasks
            .iter()
            .map(|task| (task.id, task.resolution.is_none()))
            .collect::<Vec<_>>(),
        [(1, open)]
    );
}
