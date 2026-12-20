//! The poll's judgement: who the reaper removes, who finished, and the bars the cards carry.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use ob_proto::gui::StateCard;
    use ob_sidebar::{Entry, Finish, FinishFacts, HostError, Judge as _, ReapHost, Section};
    use ob_sidebar_run::{JudgeReads, RootJudge};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    struct Host {
        clean: bool,
        removed: Rc<RefCell<Vec<String>>>,
    }

    impl ReapHost for Host {
        fn ended_for_good(&self, ws: &str) -> Result<bool, HostError> {
            Ok(ws != "live")
        }
        fn git_clean(&self, _ws: &str) -> Result<bool, HostError> {
            Ok(self.clean)
        }
        fn open_proposals(&self, _ws: &str) -> Result<u32, HostError> {
            Ok(0)
        }
        fn remove(&self, ws: &str) -> Result<(), HostError> {
            self.removed.borrow_mut().push(ws.to_owned());

            Ok(())
        }
    }

    fn reads(noted: &Rc<RefCell<Vec<String>>>) -> JudgeReads<'static> {
        let seen = Rc::clone(noted);

        JudgeReads {
            cards: Box::new(|| Ok(BTreeMap::new())),
            facts: Box::new(|ws| Some(FinishFacts { clean: ws == "tidy", landed: true, ahead: true, open_proposals: 0 })),
            now_ms: Box::new(|| 1_000.0),
            noted: Box::new(move |tab, progress| seen.borrow_mut().push(format!("{tab}:{}", progress.current))),
            orchestrator: Box::new(|tab| tab == "@orch"),
        }
    }

    fn entry(tab: &str, section: Section) -> Entry {
        Entry { tab: tab.to_owned(), section, ..Entry::default() }
    }

    #[test]
    fn an_ended_clean_workspace_is_removed_and_a_dirty_one_is_kept_as_unsaved() {
        let removed = Rc::new(RefCell::new(Vec::new()));
        let list = vec![entry("@orch", Section::Orchestration), entry("live", Section::Workspaces), entry("done", Section::Workspaces)];
        let mut clean = RootJudge::new(Host { clean: true, removed: Rc::clone(&removed) }, reads(&Rc::default()));
        let mut dirty = RootJudge::new(Host { clean: false, removed: Rc::clone(&removed) }, reads(&Rc::default()));

        assert_eq!(clean.reap(&list).expect("reap").unsaved.len(), 0);
        assert_eq!(removed.borrow().clone(), ["done"]);
        assert_eq!(dirty.reap(&list).expect("reap").unsaved.into_iter().collect::<Vec<_>>(), ["done"]);
    }

    #[test]
    fn a_stopped_workspace_finishes_only_when_clean() {
        let mut judge = RootJudge::new(Host { clean: true, removed: Rc::default() }, reads(&Rc::default()));
        let verdicts = judge.finish(&["tidy".to_owned(), "messy".to_owned()]).expect("finish");

        assert_eq!(verdicts, BTreeMap::from([("tidy".to_owned(), Finish::Finished), ("messy".to_owned(), Finish::Stalled)]));
        assert!(judge.is_orchestrator("@orch"));
        assert!(!judge.is_orchestrator("tidy"));
    }

    #[test]
    fn a_card_with_a_bar_notes_its_stage() {
        let noted = Rc::new(RefCell::new(Vec::new()));
        let mut judge = RootJudge::new(Host { clean: true, removed: Rc::default() }, reads(&noted));
        let card: StateCard = serde_json::from_value(json!({ "headline": { "key": "k", "class": "rest", "glyph": "g", "color": "grey", "text": "t" }, "chips": [], "pending": [], "progress": { "cells": [], "current": "ci", "mergeable": false, "closed": false, "text": "ci", "bar": [] } })).expect("card");

        assert_eq!(judge.progress("w", &card).map(|found| found.current), Some("ci".to_owned()));
        assert_eq!(noted.borrow().clone(), ["w:ci"]);
    }
}
