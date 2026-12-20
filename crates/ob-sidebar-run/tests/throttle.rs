//! The gate in front of a sidebar's poll: the focused tab always polls, a hidden one every `mux.hidden-poll`.

mod common;

#[cfg(test)]
mod cases {
    use std::cell::Cell;
    use std::rc::Rc;

    use ob_sidebar_run::Throttle;
    use pretty_assertions::assert_eq;

    /// Each tick of a tab whose `front` is the focused tab, one second apart from 1 000 000 ms; what each tick did.
    fn run(front: Option<&str>, ticks: i64, hidden_poll_ms: i64) -> Vec<bool> {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut mux = super::common::Fake::new();

        mux.front = front.map(str::to_owned);

        let clock = Rc::new(Cell::new(1_000_000_i64));
        let mut gate = Throttle::new(&mux, dir.path().to_path_buf(), "a", hidden_poll_ms, {
            let clock = Rc::clone(&clock);

            Box::new(move || clock.get())
        });

        (0..ticks)
            .map(|_| {
                let due = gate.due();

                clock.set(clock.get().saturating_add(1_000));

                due
            })
            .collect()
    }

    #[test]
    fn the_focused_tab_polls_every_tick() {
        assert_eq!(run(Some("a"), 4, 3_000), vec![true; 4]);
    }

    #[test]
    fn a_tab_the_multiplexer_cannot_place_polls_every_tick() {
        assert_eq!(run(None, 3, 3_000), vec![true; 3]);
    }

    #[test]
    fn a_hidden_tab_polls_first_then_once_per_interval() {
        assert_eq!(
            run(Some("b"), 8, 3_000),
            vec![true, false, false, true, false, false, true, false]
        );
    }
}
