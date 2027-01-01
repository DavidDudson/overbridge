use std::cell::RefCell;
use std::path::PathBuf;

use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;
use crate::pr_act::Reply;
use crate::testkit_bots::BOTS;

struct Fake(RefCell<Vec<String>>);

impl Gh for Fake {
    fn run(&self, args: &[String]) -> Reply {
        let line = args.join(" ");
        let stdout = if line.starts_with("pr view") {
            r#"{"isDraft":false,"reviews":[{"author":{"login":"copilot-pull-request-reviewer"}}]}"#
        } else {
            "[]"
        };

        self.0.borrow_mut().push(line);
        Reply {
            code: 0,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }
    }
}

#[test]
fn the_report_lists_each_linked_bot_in_order() -> Result<(), String> {
    let target = Target {
        slug: "o/r".to_owned(),
        pr: 7,
        dir: PathBuf::from("/nonexistent"),
        head: None,
    };
    let setup = Setup {
        askers: askers(BOTS, &target.dir)?,
        config: None,
        comment_refusal: None,
    };
    let done = report(
        &Fake(RefCell::new(Vec::new())),
        &target,
        &setup,
        Timestamp::UNIX_EPOCH,
    )?;

    assert_eq!(
        serde_json::to_string(&done).map_err(|fault| fault.to_string())?,
        r#"{"ok":true,"pr":7,"copilot":{"requested":false,"why":"already reviewed"},"coderabbit":{"requested":false,"why":"the repo shows no CodeRabbit config, comment or check"}}"#
    );
    Ok(())
}

#[rstest]
#[case::review(Some(r#"{"workspaces":{"w":{"review":{"pr":1}}}}"#), Some(true))]
#[case::own(Some(r#"{"workspaces":{"w":{}}}"#), Some(false))]
#[case::no_file(None, Some(true))]
#[case::damaged(Some("{"), None)]
fn a_review_workspace_is_refused(#[case] state: Option<&str>, #[case] held: Option<bool>) {
    let dir = tempfile::tempdir().unwrap();
    if let Some(state) = state {
        std::fs::write(dir.path().join("state.json"), state).unwrap();
    }

    assert_eq!(held_for_review(dir.path(), "w").ok(), held);
}
