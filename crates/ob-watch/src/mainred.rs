//! Main-wide CI breakage: the checks red on a repo's default branch, read for every repo in one GraphQL call.
//!
//! A check red there is red on every PR, so the watch tells one workspace to fix it, not all of them.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

use crate::facts::{CheckContext, MainBreak, failing_checks, rabbit_failed};

const BEFORE_OWNER: &str = r#":repository(owner:""#;
const BEFORE_NAME: &str = r#"",name:""#;
const AFTER_NAME: &str = r#""){defaultBranchRef{name target{...on Commit{oid statusCheckRollup{state contexts(first:100){nodes{__typename ...on CheckRun{name status conclusion} ...on StatusContext{context state}}}}}}}}"#;

/// Why a reply could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum MainRedError {
    /// The reply was not JSON.
    #[error("GitHub reply was not JSON")]
    NotJson,
    /// The reply had no `data`.
    #[error("GitHub reply had no data")]
    NoData,
}

fn is_slug(text: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
    };
    text.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

/// The slugs worth asking about, in order, with no repeats.
fn wanted(slugs: &[String]) -> Vec<&str> {
    let mut seen = BTreeSet::new();
    slugs
        .iter()
        .map(String::as_str)
        .filter(|slug| is_slug(slug) && seen.insert(*slug))
        .collect()
}

fn alias(index: usize) -> String {
    format!("r{index}")
}

/// The query for the default branch's latest checks of each of `slugs`; a slug that is not `owner/name` is left out.
#[must_use]
pub fn main_red_query(slugs: &[String]) -> String {
    let repos = slugs
        .iter()
        .filter(|slug| is_slug(slug))
        .enumerate()
        .map(|(index, slug)| {
            let (owner, name) = slug.split_once('/').unwrap_or_default();
            format!(
                "{}{BEFORE_OWNER}{owner}{BEFORE_NAME}{name}{AFTER_NAME}",
                alias(index)
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!("query{{{repos}}}")
}

fn text(node: &Value, key: &str) -> Option<String> {
    node.get(key).and_then(Value::as_str).map(str::to_owned)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MainStatus {
    Passing,
    Failing,
    Running,
}

struct Rollup {
    slug: String,
    branch: String,
    state: Option<String>,
    failing: Vec<String>,
    muted: bool,
}

fn rollups(out: &str, slugs: &[String]) -> Result<Vec<Rollup>, MainRedError> {
    let body: Value = serde_json::from_str(out)
        .ok()
        .ok_or(MainRedError::NotJson)?;
    let data = body
        .get("data")
        .filter(|node| node.is_object())
        .ok_or(MainRedError::NoData)?;
    Ok(slugs
        .iter()
        .filter(|slug| is_slug(slug))
        .enumerate()
        .filter_map(|(index, slug)| {
            let reference = data.get(alias(index))?.get("defaultBranchRef")?;
            let branch = text(reference, "name").filter(|branch| !branch.is_empty())?;
            let rollup = reference
                .get("target")?
                .get("statusCheckRollup")
                .filter(|reference| reference.is_object())?;
            let contexts: Vec<CheckContext> = rollup
                .get("contexts")
                .and_then(|ctx| ctx.get("nodes"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|node| node.is_object())
                .map(|node| CheckContext {
                    name: text(node, "name"),
                    context: text(node, "context"),
                    status: text(node, "status"),
                    conclusion: text(node, "conclusion"),
                    state: text(node, "state"),
                })
                .collect();
            Some(Rollup {
                slug: slug.clone(),
                branch,
                state: text(rollup, "state"),
                failing: failing_checks(&contexts),
                muted: rabbit_failed(&contexts),
            })
        })
        .collect())
}

/// The red checks of each repo in a reply; a repo the reply does not show (no access, no default branch) is absent.
///
/// # Errors
/// [`MainRedError::NotJson`] when `out` is not JSON, [`MainRedError::NoData`] when the reply has no `data` object.
pub fn parse_main_red(
    out: &str,
    slugs: &[String],
) -> Result<BTreeMap<String, MainBreak>, MainRedError> {
    Ok(rollups(out, slugs)?
        .into_iter()
        .map(|found| {
            let broken = MainBreak {
                branch: found.branch,
                failing: found.failing,
            };

            (found.slug, broken)
        })
        .collect())
}

/// The red checks of each of `slugs`' default branches.
///
/// Empty when GitHub could not be read, so nothing is claimed red.
/// `run` sends one query through `gh api graphql` and returns what it printed (it prints the other repos even when one errors).
pub fn read_main_red(
    slugs: &[String],
    run: impl FnOnce(&str) -> String,
) -> BTreeMap<String, MainBreak> {
    let wanted: Vec<String> = wanted(slugs).into_iter().map(str::to_owned).collect();
    if wanted.is_empty() {
        return BTreeMap::new();
    }
    let out = run(&main_red_query(&wanted));
    parse_main_red(&out, &wanted).unwrap_or_default()
}

pub fn read_main_status(
    slugs: &[String],
    run: impl FnOnce(&str) -> String,
) -> Option<BTreeMap<String, MainStatus>> {
    let wanted: Vec<String> = wanted(slugs).into_iter().map(str::to_owned).collect();
    if wanted.is_empty() {
        return Some(BTreeMap::new());
    }
    let out = run(&main_red_query(&wanted));
    let found = rollups(&out, &wanted).ok()?;

    Some(
        found
            .into_iter()
            .map(|found| {
                let status = match found.state.as_deref() {
                    _ if !found.failing.is_empty() => MainStatus::Failing,
                    Some("PENDING" | "EXPECTED") => MainStatus::Running,
                    Some("FAILURE" | "ERROR") if !found.muted => MainStatus::Failing,
                    _ => MainStatus::Passing,
                };

                (found.slug, status)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    fn slugs(list: &[&str]) -> Vec<String> {
        list.iter().map(|slug| (*slug).to_owned()).collect()
    }

    #[rstest]
    #[case::green("SUCCESS", "ci", "SUCCESS", MainStatus::Passing)]
    #[case::pending("PENDING", "ci", "", MainStatus::Running)]
    #[case::red_while_pending("PENDING", "ci", "FAILURE", MainStatus::Failing)]
    #[case::red_with_no_listed_failure("FAILURE", "ci", "CANCELLED", MainStatus::Failing)]
    #[case::errored("ERROR", "ci", "", MainStatus::Failing)]
    #[case::only_the_review_bot_is_red("FAILURE", "CodeRabbit", "FAILURE", MainStatus::Passing)]
    fn a_default_branch_reads_as_one_status(
        #[case] rollup: &str,
        #[case] name: &str,
        #[case] conclusion: &str,
        #[case] want: MainStatus,
    ) {
        let reply = json!({"data": {"r0": {"defaultBranchRef": {"name": "main", "target": {"statusCheckRollup": {
            "state": rollup,
            "contexts": {"nodes": [{"name": name, "status": "COMPLETED", "conclusion": conclusion}]},
        }}}}}});

        let got = read_main_status(&slugs(&["o/a"]), |_| reply.to_string());

        assert_eq!(got, Some(BTreeMap::from([("o/a".to_owned(), want)])));
    }

    #[test]
    fn an_unreadable_reply_is_no_status() {
        assert_eq!(read_main_status(&slugs(&["o/a"]), |_| String::new()), None);
    }

    #[test]
    fn the_query_names_each_valid_repo_once_and_skips_the_rest() {
        let got = main_red_query(&slugs(&["o/a", "not a slug", "o2/b.c"]));
        let repo = |alias: &str, owner: &str, name: &str| {
            format!(
                "{alias}:repository(owner:\"{owner}\",name:\"{name}\"){{defaultBranchRef{{name target{{...on Commit{{oid statusCheckRollup{{state contexts(first:100){{nodes{{__typename ...on CheckRun{{name status conclusion}} ...on StatusContext{{context state}}}}}}}}}}}}}}}}"
            )
        };
        assert_eq!(
            got,
            format!(
                "query{{{} {}}}",
                repo("r0", "o", "a"),
                repo("r1", "o2", "b.c")
            )
        );
    }

    #[test]
    fn red_checks_by_repo_with_aliases_following_the_valid_slugs() {
        let reply = json!({"data": {
            "r0": {"defaultBranchRef": {"name": "main", "target": {"statusCheckRollup": {"contexts": {"nodes": [
                {"__typename": "CheckRun", "name": "test", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "StatusContext", "context": "ci/deploy", "state": "ERROR"},
            ]}}}}},
            "r1": null,
            "r2": {"defaultBranchRef": {"name": "trunk", "target": {"statusCheckRollup": {"contexts": null}}}},
            "r3": {"defaultBranchRef": {"name": "main", "target": {"statusCheckRollup": null}}},
        }})
        .to_string();
        let got = parse_main_red(&reply, &slugs(&["o/a", "bad", "o/b", "o/c", "o/d", "o/e"]))
            .unwrap_or_default();
        assert_eq!(
            got,
            BTreeMap::from([
                (
                    "o/a".to_owned(),
                    MainBreak {
                        branch: "main".into(),
                        failing: slugs(&["ci/deploy", "test"])
                    }
                ),
                (
                    "o/c".to_owned(),
                    MainBreak {
                        branch: "trunk".into(),
                        failing: vec![]
                    }
                ),
            ])
        );
    }

    #[test]
    fn bad_replies_are_named() {
        assert_eq!(parse_main_red("nope", &[]), Err(MainRedError::NotJson));
        assert_eq!(parse_main_red("{}", &[]), Err(MainRedError::NoData));
        assert_eq!(
            parse_main_red(r#"{"data":null}"#, &[]),
            Err(MainRedError::NoData)
        );
    }

    #[test]
    fn reading_asks_once_and_claims_nothing_when_github_fails() {
        assert_eq!(
            read_main_red(&slugs(&["bad"]), |_| panic!("nothing to ask")),
            BTreeMap::new()
        );
        let mut asked = Vec::new();
        let got = read_main_red(&slugs(&["o/a", "o/a"]), |query| {
            asked.push(query.to_owned());
            "error: HTTP 502".to_owned()
        });
        assert_eq!(got, BTreeMap::new());
        assert_eq!(asked, [main_red_query(&slugs(&["o/a"]))]);
    }
}
