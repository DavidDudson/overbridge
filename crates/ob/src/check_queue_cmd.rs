use std::collections::HashSet;
use std::io::Write as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_check::queue::{Host as _, SystemHost};
use ob_checkq::run::stop_ticket;
use ob_checkq::ticket::OVERRIDES_FILE;
use ob_checks::{Move, live_queue, moved_by_id, ticket_pids};

const REFUSED: &str = "overbridge check-queue: only the user can move or kill a queued check. Use the window, or a terminal outside Claude.";
const USAGE: &str = "overbridge check-queue: move <id> <up|down|top|bottom> | kill <id>";

fn step_of(word: &str) -> Option<Move> {
    match word {
        "up" => Some(Move::Up),
        "down" => Some(Move::Down),
        "top" => Some(Move::Top),
        "bottom" => Some(Move::Bottom),
        _ => None,
    }
}

fn act(
    meta: &Path,
    words: &[&str],
    alive: impl Fn(&[i64]) -> HashSet<i64>,
    now_ms: i64,
) -> Result<(), String> {
    let dir = meta.join("check-queue");
    let queue = live_queue(meta, &dir, &alive(&ticket_pids(&dir)), now_ms);

    match words {
        ["kill", id] => {
            let row = queue
                .rows
                .iter()
                .find(|row| ob_checkq::ticket::file_name(&row.ticket) == *id)
                .ok_or_else(|| "that check has already left the queue".to_owned())?;
            stop_ticket(&row.ticket, &dir);

            Ok(())
        }
        ["move", id, step] => {
            let step = step_of(step).ok_or_else(|| USAGE.to_owned())?;
            let order = moved_by_id(&queue, id, step)
                .ok_or_else(|| "that check cannot move there".to_owned())?;
            ob_fs::write_json(&dir.join(OVERRIDES_FILE), &order).map_err(|err| err.to_string())
        }
        _ => Err(USAGE.to_owned()),
    }
}

pub(crate) fn run(root: &Path, words: &[String], under_agent: bool) -> i32 {
    let say = |text: &str| writeln!(std::io::stderr(), "{text}").unwrap_or_default();
    if under_agent {
        say(REFUSED);

        return 2;
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        });
    let words: Vec<&str> = words.iter().map(String::as_str).collect();

    match act(
        &root.join(".overbridge"),
        &words,
        |pids| SystemHost.pids_alive(pids),
        now_ms,
    ) {
        Ok(()) => 0,
        Err(why) => {
            say(&format!("overbridge check-queue: {why}"));

            1
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const FIRST: &str = "000000000010000-4000001.json";
    const SECOND: &str = "000000000020000-4000002.json";

    fn root() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue = dir.path().join(".overbridge/check-queue");
        std::fs::create_dir_all(&queue).expect("queue");
        for (name, pid, at) in [(FIRST, 4_000_001, 10_000), (SECOND, 4_000_002, 20_000)] {
            let ticket = format!(r#"{{"pid":{pid},"queuedAtMs":{at},"rank":0}}"#);
            std::fs::write(queue.join(name), ticket).expect("ticket");
        }

        dir
    }

    fn all(pids: &[i64]) -> HashSet<i64> {
        pids.iter().copied().collect()
    }

    #[test]
    fn a_move_writes_the_order_the_queue_reads_back() {
        let dir = root();
        let meta = dir.path().join(".overbridge");

        let moved = act(&meta, &["move", SECOND, "top"], all, 30_000);

        let queue = live_queue(
            &meta,
            &meta.join("check-queue"),
            &all(&[4_000_001, 4_000_002]),
            30_000,
        );
        let order: Vec<i64> = queue.rows.iter().map(|row| row.ticket.pid).collect();
        assert_eq!((moved, order), (Ok(()), vec![4_000_002, 4_000_001]));
    }

    #[test]
    fn a_kill_removes_only_the_named_check_and_refuses_a_gone_one() {
        const NO_SUCH_PID: i64 = 2_000_000_000;
        let dir = root();
        let meta = dir.path().join(".overbridge");
        let queue = meta.join("check-queue");
        let doomed = format!("000000000030000-{NO_SUCH_PID}.json");
        let ticket = format!(r#"{{"pid":{NO_SUCH_PID},"queuedAtMs":30000,"rank":0}}"#);
        std::fs::write(queue.join(&doomed), ticket).expect("ticket");

        let killed = act(&meta, &["kill", &doomed], all, 40_000);
        let again = act(&meta, &["kill", &doomed], all, 40_000);

        let left = [FIRST, SECOND, doomed.as_str()].map(|name| queue.join(name).exists());
        assert_eq!(
            (killed, again, left),
            (
                Ok(()),
                Err("that check has already left the queue".to_owned()),
                [true, true, false]
            )
        );
    }

    #[test]
    fn an_agent_is_refused_and_nothing_changes() {
        let dir = root();

        let code = run(
            dir.path(),
            &["move".to_owned(), SECOND.to_owned(), "top".to_owned()],
            true,
        );

        let order = dir.path().join(".overbridge/check-queue/order.state");
        assert_eq!((code, order.exists()), (2, false));
    }
}
