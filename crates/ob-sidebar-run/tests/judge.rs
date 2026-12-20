//! The poll's judgement: what the reaper left, who finished, and the bars the cards carry.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::rc::Rc;

    use ob_proto::gui::StateCard;
    use ob_sidebar::{Finish, FinishFacts, Judge as _, Reaped};
    use ob_sidebar_run::{JudgeReads, RootJudge, read_reap_marks};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn reads(noted: &Rc<RefCell<Vec<String>>>) -> JudgeReads<'static> {
        let seen = Rc::clone(noted);

        JudgeReads {
            reaped: Box::new(|| Reaped {
                unsaved: BTreeSet::from(["kept".to_owned()]),
                faults: BTreeMap::new(),
            }),
            cards: Box::new(|| Ok(BTreeMap::new())),
            facts: Box::new(|ws| {
                Some(FinishFacts {
                    clean: ws == "tidy",
                    landed: true,
                    ahead: true,
                    open_proposals: 0,
                })
            }),
            now_ms: Box::new(|| 1_000.0),
            noted: Box::new(move |tab, progress| {
                let line = format!("{tab}:{}", progress.current);

                seen.borrow_mut().push(line);
            }),
            orchestrator: Box::new(|tab| tab == "@orch"),
        }
    }

    #[test]
    fn the_reaper_marks_are_shown_as_they_were_left() {
        let mut judge = RootJudge::new(reads(&Rc::default()));

        assert_eq!(
            judge
                .reap(&[])
                .expect("reap")
                .unsaved
                .into_iter()
                .collect::<Vec<_>>(),
            ["kept"]
        );
    }

    #[test]
    fn marks_are_read_from_the_file_and_dropped_when_old_or_unreadable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("reap.json");

        assert_eq!(read_reap_marks(dir.path(), 5_000.0), Reaped::default());
        std::fs::write(
            &file,
            json!({ "at": 1_000.0, "unsaved": ["a", 7], "faults": { "b": "no git", "c": 3 } })
                .to_string(),
        )
        .expect("write");

        let fresh = read_reap_marks(dir.path(), 60_999.0);

        assert_eq!(
            (
                fresh.unsaved.into_iter().collect::<Vec<_>>(),
                fresh.faults.into_iter().collect::<Vec<_>>()
            ),
            (
                vec!["a".to_owned()],
                vec![("b".to_owned(), "no git".to_owned())]
            )
        );
        assert_eq!(read_reap_marks(dir.path(), 61_001.0), Reaped::default());
        std::fs::write(&file, "[]").expect("write");
        assert_eq!(read_reap_marks(dir.path(), 5_000.0), Reaped::default());
    }

    #[test]
    fn a_stopped_workspace_finishes_only_when_clean() {
        let mut judge = RootJudge::new(reads(&Rc::default()));
        let verdicts = judge
            .finish(&["tidy".to_owned(), "messy".to_owned()])
            .expect("finish");

        assert_eq!(
            verdicts,
            BTreeMap::from([
                ("tidy".to_owned(), Finish::Finished),
                ("messy".to_owned(), Finish::Stalled)
            ])
        );
        assert!(judge.is_orchestrator("@orch"));
        assert!(!judge.is_orchestrator("tidy"));
    }

    #[test]
    fn a_card_with_a_bar_notes_its_stage() {
        let noted = Rc::new(RefCell::new(Vec::new()));
        let mut judge = RootJudge::new(reads(&noted));
        let card: StateCard = serde_json::from_value(json!({ "headline": { "key": "k", "class": "rest", "glyph": "g", "color": "grey", "text": "t" }, "chips": [], "pending": [], "progress": { "cells": [], "current": "ci", "mergeable": false, "closed": false, "text": "ci", "bar": [] } })).expect("card");

        assert_eq!(
            judge.progress("w", &card).map(|found| found.current),
            Some("ci".to_owned())
        );
        assert_eq!(noted.borrow().clone(), ["w:ci"]);
    }
}
