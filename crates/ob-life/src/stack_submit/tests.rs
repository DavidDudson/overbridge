use std::path::Path;

use ob_stacks::{Layer, Stack};
use ob_work::ship_block::{At, ReadError, Reads, Tree};
use rstest::rstest;
use serde_json::json;

use super::{Submit, stack_hold, submit_words};

/// Whether the submit passes `--open`.
#[derive(Clone, Copy)]
enum Drafts {
    Kept,
    Readied,
}

#[derive(Clone, Copy)]
enum Checks {
    Green,
    Red,
}

/// `git` as the test says it: `conflicting` names the base that conflicts.
struct Said {
    conflicting: &'static str,
}

impl Tree for Said {
    fn remote_of(&self, _: &Path, _: &str) -> Result<Option<String>, ReadError> {
        Ok(None)
    }

    fn conflicts(
        &self,
        _: &Path,
        _: Option<&str>,
        base: &str,
        head: &str,
    ) -> Result<bool, ReadError> {
        Ok(base == self.conflicting || head == self.conflicting)
    }

    fn remote_tip(&self, _: &Path, _: &str, _: &str) -> Result<Option<String>, ReadError> {
        Ok(None)
    }

    fn local_tip(&self, _: &Path, branch: &str) -> Result<String, ReadError> {
        Ok(format!("{branch}-sha"))
    }
}

/// The PR of `low` is `low`; `top` has none. Every check read finds `lint` failing when red.
fn hold(low: &str, drafts: Drafts, checks: Checks, conflicting: &'static str) -> Option<String> {
    let gh = |args: &[&str]| {
        if args.starts_with(&["pr", "list"]) {
            return Ok(match args.get(5) {
                Some(&"low") => low.to_owned(),
                _ => "[]".to_owned(),
            });
        }
        if args.iter().any(|word| word.contains("reviewThreads")) {
            return Ok(
                json!({"data": {"repository": {"pullRequest": {"reviewThreads": {
                    "pageInfo": {"hasNextPage": false}, "nodes": [{"isResolved": args.contains(&"number=2")}],
                }}}}})
                .to_string(),
            );
        }
        let nodes = match checks {
            Checks::Red => json!([{"context": "lint", "state": "ERROR"}]),
            Checks::Green => json!([]),
        };

        Ok(
            json!({"data": {"repository": {"object": {"statusCheckRollup": {"contexts": {
                "pageInfo": {"hasNextPage": false}, "nodes": nodes,
            }}}}}})
            .to_string(),
        )
    };
    let tree = Said { conflicting };
    let reads = Reads {
        bots: crate::testkit_bots::BOTS,
        forge: ob_provider_github_run::FORGE,
        gh: &gh,
        tree: &tree,
        repo: "o/r",
    };
    let at = At {
        dir: ".".into(),
        remote: "origin".to_owned(),
    };
    let stack = Stack {
        number: None,
        trunk: "main".to_owned(),
        layers: ["low", "top"]
            .map(|branch| Layer {
                branch: branch.to_owned(),
                pr: None,
            })
            .into(),
    };

    let submit = Submit {
        at: &at,
        heads: "o/r",
        stack: &stack,
        readies: matches!(drafts, Drafts::Readied),
    };

    stack_hold(reads, &submit, |_| None)
}

const NONE: &str = "[]";
const READY: &str = r#"[{"number":1,"state":"OPEN","isDraft":false}]"#;
const DRAFT: &str = r#"[{"number":1,"state":"OPEN","isDraft":true,"headRefOid":"a","baseRefName":"main","mergeable":"MERGEABLE","statusCheckRollup":[]}]"#;
const MERGED: &str = r#"[{"number":1,"state":"MERGED","isDraft":false,"headRefOid":"low-sha"}]"#;
const REUSED: &str = r#"[{"number":1,"state":"MERGED","isDraft":false,"headRefOid":"old"}]"#;
const CLEAN_DRAFT: &str = r#"[{"number":2,"state":"OPEN","isDraft":true,"headRefOid":"a","baseRefName":"main","mergeable":"MERGEABLE","statusCheckRollup":[]}]"#;
const FORKED_DRAFT: &str = r#"[{"number":1,"state":"OPEN","isDraft":true,"isCrossRepository":true,"headRepositoryOwner":{"login":"o"},"headRefOid":"a","baseRefName":"main","mergeable":"MERGEABLE","statusCheckRollup":[]}]"#;

#[rstest]
#[case::clean(NONE, Drafts::Kept, Checks::Green, "", None)]
#[case::new_layer_conflicts(
    NONE,
    Drafts::Kept,
    Checks::Green,
    "main",
    Some("`low`: not shipped: conflicts with its base `main`")
)]
#[case::conflicts_with_the_layer_below(
    READY,
    Drafts::Kept,
    Checks::Green,
    "low",
    Some("`top`: not shipped: conflicts with its base `low`")
)]
#[case::failing_head(
    READY,
    Drafts::Kept,
    Checks::Red,
    "",
    Some("`top`: not shipped: failing check(s) on the head: lint")
)]
#[case::ready_layer_is_only_pushed(READY, Drafts::Readied, Checks::Green, "main", None)]
#[case::draft_kept_draft(DRAFT, Drafts::Kept, Checks::Green, "main", None)]
#[case::draft_readied(
    DRAFT,
    Drafts::Readied,
    Checks::Green,
    "",
    Some("`low`: not shipped: 1 unresolved review thread(s)")
)]
#[case::merged_layer_is_no_base(MERGED, Drafts::Kept, Checks::Green, "low", None)]
#[case::draft_readied_with_a_local_conflict(
    CLEAN_DRAFT,
    Drafts::Readied,
    Checks::Green,
    "low-sha",
    Some("`low`: not shipped: conflicts with its base `main`")
)]
#[case::own_draft_from_a_fork(
    FORKED_DRAFT,
    Drafts::Readied,
    Checks::Green,
    "",
    Some("`low`: not shipped: 1 unresolved review thread(s)")
)]
#[case::merged_name_reused(
    REUSED,
    Drafts::Kept,
    Checks::Green,
    "main",
    Some("`low`: not shipped: conflicts with its base `main`")
)]
#[case::unreadable(
    "nonsense",
    Drafts::Kept,
    Checks::Green,
    "",
    Some("could not read the PR of `low`")
)]
fn a_layer_it_would_open_or_ready_holds_the_submit(
    #[case] low: &str,
    #[case] drafts: Drafts,
    #[case] checks: Checks,
    #[case] conflicting: &'static str,
    #[case] want: Option<&str>,
) {
    let got = hold(low, drafts, checks, conflicting);

    match want {
        Some(want) => assert!(
            got.as_deref().is_some_and(|got| got.starts_with(want)),
            "{got:?}"
        ),
        None => assert_eq!(got, None),
    }
}

#[rstest]
#[case::flags(&["--auto", "--open", "--remote", "up"], true)]
#[case::unknown(&["--force"], false)]
#[case::remote_without_a_name(&["--remote"], false)]
fn only_known_flags_are_passed_on(#[case] flags: &[&str], #[case] passes: bool) {
    let words: Vec<String> = ["pr", "submit"]
        .iter()
        .chain(flags)
        .map(|word| (*word).to_owned())
        .collect();

    assert_eq!(submit_words(&words).is_ok(), passes);
}
