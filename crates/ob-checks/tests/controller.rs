use ob_checkq::ticket::{QueueOverrides, file_name};
use ob_checks::{
    Call, ChecksMode, Controller, Move, MoveError, QueueData, QueueEstimates, RecentCheck, Source,
    Ticket, Tool, check_rows,
};
use pretty_assertions::assert_eq;
use rstest::rstest;

fn ticket(pid: i64, command: &str) -> Ticket {
    Ticket {
        pid,
        ws: "ws".to_owned(),
        repo: "app".to_owned(),
        command: command.to_owned(),
        queued_at_ms: pid,
        priority: None,
        rank: Some(0),
        icon: None,
        heavy: None,
        peak_bytes: None,
        run_pid: None,
        running_since_ms: None,
        hold: None,
        lane: None,
        requeued_at_ms: None,
        armada: None,
        behind: None,
        kind: None,
    }
}

#[derive(Default)]
struct Fake {
    waiting: Vec<Ticket>,
    calls: Vec<Call>,
    killed: Vec<String>,
    moved: Vec<(String, Move)>,
    since: Vec<i64>,
}

impl Source for Fake {
    fn queue(&mut self, _: i64) -> QueueData {
        QueueData {
            rows: check_rows(
                &[],
                &self.waiting,
                &QueueOverrides::new(),
                &QueueEstimates::default(),
            ),
            ..QueueData::default()
        }
    }

    fn move_check(&mut self, name: &str, step: Move) -> Result<(), MoveError> {
        self.moved.push((name.to_owned(), step));

        Ok(())
    }

    fn kill_check(&mut self, name: &str) -> Option<Ticket> {
        self.killed.push(name.to_owned());

        self.waiting
            .iter()
            .find(|item| file_name(item) == name)
            .cloned()
    }

    fn checks(&mut self, _: i64, _: i64) -> Vec<RecentCheck> {
        Vec::new()
    }

    fn calls(&mut self, _: Tool, since_ms: i64, _: i64) -> Vec<Call> {
        self.since.push(since_ms);

        self.calls.clone()
    }
}

fn queued() -> Fake {
    Fake {
        waiting: vec![ticket(1, "lint"), ticket(2, "test")],
        ..Fake::default()
    }
}

fn call(id: &str, end: f64, failed: bool) -> Call {
    Call {
        ws: "ws".to_owned(),
        tool: "Bash".to_owned(),
        start: 0.0,
        end: Some(end),
        failed,
        cls: None,
        label: Some(id.to_owned()),
        id: id.to_owned(),
        turn: 0,
        pattern: None,
        out: None,
        err: None,
        fail: None,
        ctx: None,
    }
}

fn open(source: &mut Fake, mode: ChecksMode) -> Controller {
    let mut view = Controller::default();
    view.show(source, mode, 10_000_000);

    view
}

fn press(view: &mut Controller, source: &mut Fake, keys: &[&str]) -> String {
    for key in keys {
        view.key(source, key, 10_000_000);
    }

    view.lines(12, 200, 10_000_000).join("\n")
}

#[rstest]
#[case::confirmed(&["j", "d", "y"], vec!["000000000000002-2.json"], "Killed ws/app: test")]
#[case::cancelled(&["d", "j", "y"], vec![], "K/J T/B reorder")]
fn d_kills_only_after_y(#[case] keys: &[&str], #[case] killed: Vec<&str>, #[case] shown: &str) {
    let mut source = queued();
    let mut view = open(&mut source, ChecksMode::Queue);

    let screen = press(&mut view, &mut source, keys);

    assert_eq!(source.killed, killed);
    assert!(screen.contains(shown), "{screen}");
}

#[test]
fn moves_are_refused_until_the_queue_is_in_run_order() {
    let mut source = queued();
    let mut view = open(&mut source, ChecksMode::Queue);

    let screen = press(&mut view, &mut source, &[">", ">", "J"]);

    assert!(screen.contains("Sort by # (queue order) to move checks"));
    assert_eq!(source.moved, vec![]);
}

#[test]
fn the_cursor_stays_on_its_check_when_the_queue_changes() {
    let mut source = queued();
    let mut view = open(&mut source, ChecksMode::Queue);
    press(&mut view, &mut source, &["j"]);

    source.waiting.insert(0, ticket(0, "build"));
    press(&mut view, &mut source, &["r", "T"]);

    assert_eq!(
        source.moved,
        vec![("000000000000002-2.json".to_owned(), Move::Top)]
    );
}

#[test]
fn slash_cycles_the_filter_and_t_raises_the_threshold() {
    let mut source = Fake {
        calls: vec![call("quick", 1_000.0, true), call("slow", 120_000.0, false)],
        ..Fake::default()
    };
    let mut view = open(&mut source, ChecksMode::BashCalls);

    let slow = press(&mut view, &mut source, &["/"]);
    let slower = press(&mut view, &mut source, &["t"]);
    let failed = press(&mut view, &mut source, &["/"]);

    assert!(slow.contains("slow > 1m00s · 1 of 2"), "{slow}");
    assert!(slower.contains("slow > 5m00s · 0 of 2"), "{slower}");
    assert!(failed.contains("failed · 1 of 2"), "{failed}");
}

#[test]
fn a_new_window_puts_the_cursor_back_on_the_first_row() {
    let mut source = Fake {
        calls: vec![
            call("slow", 120_000.0, false),
            call("quick", 1_000.0, false),
        ],
        ..Fake::default()
    };
    let mut view = open(&mut source, ChecksMode::BashCalls);
    press(&mut view, &mut source, &["j"]);

    source.calls.push(call("slowest", 600_000.0, false));
    view.set_window("all", None);
    view.reload(&mut source, 10_000_000);
    let screen = view.lines(12, 200, 10_000_000);

    let cursor = screen.iter().find(|line| line.contains("\u{1b}[7m"));
    assert!(
        cursor.is_some_and(|line| line.contains("slowest")),
        "{screen:?}"
    );
}

#[test]
fn history_views_reread_every_five_seconds_over_their_own_window() {
    let mut source = Fake::default();
    let mut view = open(&mut source, ChecksMode::ToolCalls);

    view.tick(&mut source, 10_004_999);
    view.tick(&mut source, 10_005_000);
    view.set_window("all", None);
    view.reload(&mut source, 10_005_000);

    assert_eq!(source.since, vec![6_400_000, 6_405_000, 0]);
}

#[test]
fn row_keys_drop_the_armada_while_an_older_ticket_is_queued() {
    let waiting = [
        Ticket {
            armada: Some(3),
            ..ticket(1, "new")
        },
        Ticket {
            armada: None,
            ..ticket(2, "old")
        },
    ];

    let rows = check_rows(
        &[],
        &waiting,
        &QueueOverrides::default(),
        &QueueEstimates::default(),
    );

    assert_eq!(rows.iter().map(|row| row.key).collect::<Vec<_>>(), [1, 2]);
}
