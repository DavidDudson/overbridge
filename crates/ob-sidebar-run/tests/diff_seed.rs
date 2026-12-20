//! Seeding the diff column: only the focused workspace tab, once, beside Claude, and Claude keeps focus.

mod common;

#[cfg(test)]
mod cases {
    use ob_mux::tmux::{Direction, MuxPane};
    use ob_sidebar_run::DiffSeeder;
    use pretty_assertions::assert_eq;

    use super::common::Fake;

    fn pane(id: &str, title: &str, exited: bool) -> MuxPane {
        MuxPane {
            id: id.to_owned(),
            tab: "w1".to_owned(),
            title: title.to_owned(),
            exited,
        }
    }

    fn tab(extra: &[MuxPane]) -> Fake {
        let mut mux = Fake::new();

        mux.panes = vec![pane("%1", "sidebar", false)];
        mux.panes.extend(extra.iter().cloned());

        mux
    }

    fn seeder<'a>(mux: &'a Fake, own: &str) -> DiffSeeder<'a> {
        DiffSeeder::new(mux, own, &["ob".to_owned()], "/root/w1")
    }

    #[test]
    fn the_diff_opens_right_of_claude_and_claude_takes_focus_back() {
        let mux = tab(&[pane("%5", "w1 · claude", false)]);
        let mut seed = seeder(&mux, "w1");

        seed.seed(Some("w1"));
        seed.seed(Some("w1"));

        let opened = mux.opened.borrow();

        assert_eq!(opened.len(), 1);
        assert_eq!(
            (
                opened[0].anchor.as_str(),
                opened[0].direction,
                opened[0].title.as_str(),
                opened[0].cwd.as_str(),
                opened[0].command.clone()
            ),
            (
                "%5",
                Direction::Right,
                "w1 · diff",
                "/root/w1",
                vec!["ob", "diff", "pane", "--ws", "w1"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            )
        );
        assert_eq!(*mux.focused.borrow(), ["%5"]);
    }

    #[test]
    fn a_refused_open_is_not_retried_and_keeps_focus_where_it_was() {
        let mut mux = tab(&[pane("%5", "w1 · claude", false)]);

        mux.opens = false;

        let mut seed = seeder(&mux, "w1");

        seed.seed(Some("w1"));
        seed.seed(Some("w1"));

        assert_eq!(
            (mux.opened.borrow().len(), mux.focused.borrow().len()),
            (1, 0)
        );
    }

    #[test]
    fn nothing_opens_out_of_view_on_an_orchestration_tab_or_with_a_diff_already() {
        let claude = pane("%5", "w1 · claude", false);
        let with_diff = tab(&[claude.clone(), pane("%6", "w1 · diff", false)]);
        let plain = tab(&[claude]);

        seeder(&plain, "w1").seed(Some("w2"));
        seeder(&plain, "w1").seed(None);
        seeder(&plain, "@prs").seed(Some("@prs"));
        seeder(&with_diff, "w1").seed(Some("w1"));

        assert_eq!(
            plain.opened.borrow().len() + with_diff.opened.borrow().len(),
            0
        );
    }

    #[test]
    fn it_waits_for_the_panes_and_stops_for_an_exited_claude() {
        let mut mux = Fake::new();
        let mut seed = seeder(&mux, "w1");

        seed.seed(Some("w1"));
        assert_eq!(mux.opened.borrow().len(), 0);

        // the tab's panes show up later: the next poll opens the diff
        drop(seed);
        mux.panes = vec![
            pane("%1", "sidebar", false),
            pane("%5", "w1 · claude", false),
        ];
        let mut seed = seeder(&mux, "w1");

        seed.seed(Some("w1"));
        assert_eq!(mux.opened.borrow().len(), 1);

        let gone = tab(&[pane("%5", "w1 · claude", true)]);
        let mut seed = seeder(&gone, "w1");

        seed.seed(Some("w1"));
        seed.seed(Some("w1"));
        assert_eq!(gone.opened.borrow().len(), 0);
    }
}
