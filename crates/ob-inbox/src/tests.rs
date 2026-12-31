use std::fs;

use ob_fs::SystemPace;
use ob_proto::state::TaskResult;
use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

fn meta() -> tempfile::TempDir {
    let meta = tempfile::tempdir().expect("tmp");
    fs::write(
        meta.path().join("state.json"),
        r#"{"version":1,"workspaces":{"w1":{}}}"#,
    )
    .expect("state");

    meta
}

fn tasks(meta: &Path) -> Vec<Task> {
    change_tasks(meta, "w1", &SystemPace, 0, |tasks| Ok(tasks.clone())).expect("tasks")
}

fn sources(meta: &Path) -> Vec<(Option<String>, TaskKind, String)> {
    tasks(meta)
        .into_iter()
        .map(|task| (task.source, task.kind, task.title))
        .collect()
}

#[rstest]
#[case("conflict", Some(TaskKind::Conflict))]
#[case("ci-failure", Some(TaskKind::Ci))]
#[case("review-feedback", Some(TaskKind::Ack))]
#[case("message", Some(TaskKind::Ack))]
#[case("next-stack", Some(TaskKind::Impl))]
#[case("check-result", None)]
#[case("info", None)]
fn each_category_opens_its_kind(#[case] category: &str, #[case] kind: Option<TaskKind>) {
    assert_eq!(kind_of(category), kind);
}

#[test]
fn a_repeated_once_event_leaves_one_task_and_one_event() {
    let meta = meta();
    let once = Once {
        id: "blocker:t:merged",
        category: "next-stack",
        priority: 5,
        summary: "your blocker merged",
        body: "carry on",
        sender: Sender::Watch.key(),
    };

    let pushed = [(), ()].map(|()| push_once(meta.path(), "w1", &once, &SystemPace));

    assert_eq!(pushed, [true, true]);
    assert!(tasks(meta.path())[0].automated);
    assert_eq!(inbox::read(meta.path(), "w1").len(), 1);
    assert_eq!(
        sources(meta.path()),
        [(
            Some("blocker:t:merged".to_owned()),
            TaskKind::Impl,
            "your blocker merged".to_owned()
        )]
    );
}

#[test]
fn a_message_opens_an_ack_task_and_a_notice_opens_none() {
    let meta = meta();

    assert!(push(meta.path(), "w1", Notice::Info, "fyi", &SystemPace));
    assert!(push(
        meta.path(),
        "w1",
        Notice::Message(Sender::You),
        "\nship it\nnow",
        &SystemPace
    ));

    let got = tasks(meta.path());
    assert_eq!(
        got.iter()
            .map(|task| (task.kind.clone(), task.title.as_str()))
            .collect::<Vec<_>>(),
        [(TaskKind::Ack, "answer: ship it")]
    );
}

#[rstest]
#[case::you(Notice::Message(Sender::You), false)]
#[case::agent(Notice::Message(Sender::Agent), true)]
#[case::orchestrator(Notice::Message(Sender::Orchestrator), true)]
#[case::your_proposal(Notice::Proposal, false)]
fn only_what_you_did_not_send_opens_an_automated_task(
    #[case] notice: Notice,
    #[case] automated: bool,
) {
    let meta = meta();

    assert!(push(meta.path(), "w1", notice, "go", &SystemPace));

    assert_eq!(tasks(meta.path())[0].automated, automated);
}

#[test]
fn a_workspace_without_a_record_still_gets_the_event() {
    let meta = meta();

    assert!(push(
        meta.path(),
        "@root",
        Notice::Message(Sender::You),
        "hi",
        &SystemPace
    ));

    assert_eq!(inbox::read(meta.path(), "@root").len(), 1);
}

#[test]
fn a_raise_reopens_a_resolved_task_of_the_same_source() {
    let meta = meta();
    let asked = Raise {
        source: "ci:o/r#1".to_owned(),
        kind: TaskKind::Ci,
        title: "CI is red on o/r#1".to_owned(),
        automated: true,
    };
    raise(meta.path(), "w1", std::slice::from_ref(&asked), &SystemPace).expect("raise");
    change_tasks(meta.path(), "w1", &SystemPace, 0, |tasks| {
        ob_task::resolve(tasks, 1, TaskResult::Done, (None, None), "t")
            .map_err(|why| why.to_string())
    })
    .expect("resolve");

    raise(meta.path(), "w1", &[asked], &SystemPace).expect("raise");

    let got = tasks(meta.path());
    assert_eq!((got.len(), got[0].resolution.is_none()), (1, true));
}
