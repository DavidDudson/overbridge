//! The presence ping: when a pane sends it, and that a ping still out holds the next one back.

#[cfg(test)]
mod cases {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use ob_sidebar_run::{Presence, in_background};
    use pretty_assertions::assert_eq;

    #[test]
    fn a_ping_goes_on_the_first_beat_then_once_per_interval_and_after_the_clock_goes_back() {
        let now = Rc::new(Cell::new(0_u64));
        let pings = Rc::new(Cell::new(0_u32));
        let mut presence = Presence::new(
            10_000,
            Box::new({
                let now = Rc::clone(&now);

                move || now.get()
            }),
            Box::new({
                let pings = Rc::clone(&pings);

                move || pings.set(pings.get() + 1)
            }),
        );
        // (clock, pings so far)
        let table = [
            (5_000, 1),
            (9_999, 1),
            (10_000, 2),
            (16_000, 2),
            (100, 3),
            (10_100, 4),
        ];
        let mut seen = Vec::new();

        presence.beat();

        for (at, _want) in table {
            now.set(at);
            presence.beat();
            seen.push((at, pings.get()));
        }

        assert_eq!(seen, table);
    }

    #[test]
    fn a_ping_still_out_holds_the_next_one_back_and_gets_the_timeout() {
        let (entered_tx, entered) = mpsc::channel::<()>();
        let (release, held) = mpsc::channel::<()>();
        let held = Mutex::new(held);
        let calls = Arc::new(AtomicUsize::new(0));
        let timeouts = Arc::new(Mutex::new(Vec::new()));
        let ping: Arc<ob_sidebar_run::Ping> = Arc::new({
            let (calls, timeouts) = (Arc::clone(&calls), Arc::clone(&timeouts));
            let entered_tx = Mutex::new(entered_tx);

            move |timeout| {
                calls.fetch_add(1, Ordering::SeqCst);
                timeouts.lock().expect("lock").push(timeout);
                entered_tx.lock().expect("lock").send(()).expect("send");
                held.lock().expect("lock").recv().expect("release");
            }
        });
        let mut send = in_background(ping, Duration::from_secs(5));

        send();
        entered.recv().expect("the ping started");
        send();
        send();

        assert_eq!(
            (
                calls.load(Ordering::SeqCst),
                timeouts.lock().expect("lock").clone()
            ),
            (1, vec![Duration::from_secs(5)])
        );

        release.send(()).expect("release");
    }
}
