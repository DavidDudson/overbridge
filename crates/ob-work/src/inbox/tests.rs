use std::cell::{Cell, RefCell};
use std::time::SystemTime;

use ob_fs::inbox::Notice;
use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

/// A clock that moves only when the wait pauses, doing `then` on the second pause.
struct Fake {
    now: Cell<SystemTime>,
    pauses: Cell<u32>,
    then: RefCell<Box<dyn FnMut()>>,
}

impl Fake {
    fn new(then: impl FnMut() + 'static) -> Self {
        Self {
            now: Cell::new(UNIX_EPOCH),
            pauses: Cell::new(0),
            then: RefCell::new(Box::new(then)),
        }
    }
}

impl Pace for Fake {
    fn now(&self) -> SystemTime {
        self.now.get()
    }

    fn pause(&self, span: Duration) {
        let now = self.now.get();
        self.now.set(now.checked_add(span).unwrap_or(now));
        self.pauses.set(self.pauses.get().saturating_add(1));
        if self.pauses.get() == 2 {
            (self.then.borrow_mut())();
        }
    }
}

fn say(meta: &Path, text: &str) {
    assert!(ob_fs::inbox::push(meta, "w1", Notice::Info, text, &SystemPace).is_some());
}

fn newest(meta: &Path) -> String {
    read_events(meta, "w1")
        .pop()
        .map(|event| event.id)
        .unwrap_or_default()
}

fn mark_all_read(meta: &Path) {
    let ids: Vec<String> = read_events(meta, "w1")
        .into_iter()
        .map(|event| event.id)
        .collect();

    assert!(update(meta, "w1", &SystemPace, |all| marked_read(
        all,
        &ids,
        Route::Wait,
        u64::MAX
    )));
}

#[rstest]
#[case::by_id(&["info-1"], 0, "inbox: acknowledged 1\n", false)]
#[case::all_delivered(&["--all"], 0, "inbox: acknowledged 1\n", false)]
fn a_delivered_event_is_acknowledged(
    #[case] args: &[&str],
    #[case] code: i32,
    #[case] said: &str,
    #[case] waiting: bool,
) {
    let meta = tempfile::tempdir().expect("tempdir");
    let meta = meta.path();
    pushed(meta, "info-1");
    mark_all_read(meta);
    let flags = parse(args).expect("flags");

    let (exit, out) = printed(|io| ack(meta, "w1", &flags, io));

    assert_eq!((exit, out.as_str()), (Exit::Code(code), said));
    assert_eq!(read_events(meta, "w1")[0].awaits_ack(), waiting);
}

#[test]
fn an_undelivered_event_is_not_acknowledged() {
    let meta = tempfile::tempdir().expect("tempdir");
    let meta = meta.path();
    pushed(meta, "info-1");
    let flags = parse(&["info-1"]).expect("flags");

    let (exit, _) = printed(|io| ack(meta, "w1", &flags, io));

    assert_eq!(exit, Exit::Code(1));
    assert!(read_events(meta, "w1")[0].awaits_ack());
}

#[rstest]
#[case::unknown_id(&["typo"], 1)]
#[case::all_beside_an_undelivered_event(&["--all"], 0)]
fn ack_fails_only_for_a_named_event_it_cannot_take(#[case] args: &[&str], #[case] code: i32) {
    let meta = tempfile::tempdir().expect("tempdir");
    let meta = meta.path();
    pushed(meta, "info-1");
    mark_all_read(meta);
    pushed(meta, "info-2");
    let flags = parse(args).expect("flags");

    let (exit, _) = printed(|io| ack(meta, "w1", &flags, io));

    assert_eq!(exit, Exit::Code(code));
}

#[test]
fn an_undelivered_event_lists_the_id_to_acknowledge() {
    let meta = tempfile::tempdir().expect("tempdir");
    let meta = meta.path();
    pushed(meta, "info-1");

    assert!(render(&read_events(meta, "w1")).contains("(unacknowledged: info-1)"));
}

fn pushed(meta: &Path, id: &str) {
    let flags = parse(&["--category", "info", "--summary", "s", "--id", id]).expect("flags");
    let (exit, _) = printed(|io| push(meta, "w1", flags, io));

    assert_eq!(exit, Exit::Code(0));
}

/// What `call` printed.
fn printed(call: impl FnOnce(&mut Io<'_>) -> Exit) -> (Exit, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = call(&mut Io {
        now_ms: 0,
        out: &mut out,
        err: &mut err,
    });
    out.extend(err);

    (exit, String::from_utf8(out).expect("utf8"))
}

fn flags(words: &[&str]) -> Flags {
    parse(words).expect("flags")
}

#[derive(Debug, Clone, Copy)]
enum Arrival {
    AlreadyUnread,
    Later,
    LaterAndReadElsewhere,
    Never,
}

#[rstest]
#[case(
    Arrival::AlreadyUnread,
    "[info] (unacknowledged: {id}) a notice from overbridge\nhello\n",
    0
)]
#[case(
    Arrival::Later,
    "[info] (unacknowledged: {id}) a notice from overbridge\nhello\n",
    2
)]
#[case(
    Arrival::LaterAndReadElsewhere,
    "[info] (read) a notice from overbridge\nhello\n",
    2
)]
#[case(Arrival::Never, "inbox: nothing new after 2s\n", 4)]
fn wait_returns_the_first_new_event_or_times_out(
    #[case] arrival: Arrival,
    #[case] want: &str,
    #[case] pauses: u32,
) {
    let dir = tempfile::tempdir().expect("tmp");
    let meta = dir.path().to_path_buf();
    say(&meta, "old");
    mark_all_read(&meta);
    if matches!(arrival, Arrival::AlreadyUnread) {
        say(&meta, "hello");
    }
    let later = meta.clone();
    let pace = Fake::new(move || match arrival {
        Arrival::Later => say(&later, "hello"),
        Arrival::LaterAndReadElsewhere => {
            say(&later, "hello");
            mark_all_read(&later);
            assert!(acknowledge(&later, "w1", None, &SystemPace).is_some());
        }
        Arrival::AlreadyUnread | Arrival::Never => {}
    });

    let got = printed(|io| wait(&meta, "w1", &flags(&["--timeout", "2"]), &pace, io));

    assert_eq!(
        (got, pace.pauses.get()),
        (
            (Exit::Code(0), want.replace("{id}", &newest(&meta))),
            pauses
        )
    );
    assert_eq!(unread(&read_events(&meta, "w1")), []);
}

#[test]
fn a_deferred_wait_reports_the_unread_ids_and_takes_no_lock() {
    let dir = tempfile::tempdir().expect("tmp");
    say(dir.path(), "hello");
    let id = read_events(dir.path(), "w1")[0].id.clone();
    std::fs::create_dir_all(format!(
        "{}.lock",
        ob_fs::inbox::path(dir.path(), "w1").display()
    ))
    .expect("lock");
    let pace = Fake::new(|| {});

    let got = printed(|io| wait(dir.path(), "w1", &flags(&["--defer-read"]), &pace, io));

    let receipt = json!({ "meta": dir.path(), "ws": "w1", "ids": [&id] });
    assert_eq!(
        got,
        (
            Exit::Code(0),
            format!("[info] (unacknowledged: {id}) a notice from overbridge\nhello\n{receipt}\n")
        )
    );
    assert_eq!(unread(&read_events(dir.path(), "w1")).len(), 1);
    assert_eq!(pace.pauses.get(), 0);
}

#[test]
fn wait_refuses_a_limit_over_540_seconds() {
    let dir = tempfile::tempdir().expect("tmp");
    let pace = Fake::new(|| {});

    let (exit, _) = printed(|io| wait(dir.path(), "w1", &flags(&["--timeout=541"]), &pace, io));

    assert_eq!((exit, pace.pauses.get()), (Exit::Code(1), 0));
}

#[test]
fn ls_shows_read_and_unread_events_without_marking_them() {
    let dir = tempfile::tempdir().expect("tmp");
    say(dir.path(), "old");
    mark_all_read(dir.path());
    assert!(acknowledge(dir.path(), "w1", None, &SystemPace).is_some());
    say(dir.path(), "new");
    let id = newest(dir.path());

    for (words, want) in [
        (
            &[][..],
            "[info] (read) a notice from overbridge\nold\n\n[info] (unacknowledged: {id}) a notice from overbridge\nnew\n",
        ),
        (
            &["--unread"][..],
            "[info] (unacknowledged: {id}) a notice from overbridge\nnew\n",
        ),
    ] {
        let got = printed(|io| ls(dir.path(), "w1", &flags(words), io));

        assert_eq!(got, (Exit::Code(0), want.replace("{id}", &id)));
    }
    assert_eq!(unread(&read_events(dir.path(), "w1")).len(), 1);
}

#[test]
fn a_pushed_event_opens_one_task_and_info_opens_none() {
    let dir = tempfile::tempdir().expect("tmp");
    std::fs::write(
        dir.path().join("state.json"),
        r#"{"version":1,"workspaces":{"w1":{}}}"#,
    )
    .expect("state");

    for (category, id) in [("conflict", "a"), ("conflict", "a"), ("info", "b")] {
        let words = ["--category", category, "--summary", "fix it", "--id", id];
        let (exit, _) = printed(|io| push(dir.path(), "w1", flags(&words), io));

        assert_eq!(exit, Exit::Code(0));
    }

    let got = ob_inbox::change_tasks(dir.path(), "w1", &SystemPace, 0, |tasks| Ok(tasks.clone()))
        .expect("tasks");
    assert_eq!(
        got.iter()
            .map(|task| (task.source.as_deref(), task.title.as_str()))
            .collect::<Vec<_>>(),
        [(Some("a"), "fix it")]
    );
}

#[test]
fn each_read_records_its_route() {
    let dir = tempfile::tempdir().expect("tmp");
    let meta = dir.path();

    say(meta, "a");
    let _read = printed(|io| read(meta, "w1", &flags(&[]), io));
    say(meta, "b");
    let _waited = printed(|io| wait(meta, "w1", &flags(&[]), &Fake::new(|| {}), io));

    let routes: Vec<_> = read_events(meta, "w1")
        .into_iter()
        .filter_map(|event| event.route)
        .collect();

    // the fake clock starts at the epoch, so the wait's own mark drops nothing
    assert_eq!(routes, ["tool-call", "wait"]);
}
