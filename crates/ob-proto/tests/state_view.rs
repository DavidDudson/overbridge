//! The tolerant read view against good, partial and malformed files.

use ob_proto::state_view::{Claim, Record, StateError, Workspaces, parse};
use pretty_assertions::assert_eq;
use rstest::rstest;

fn base(text: &str) -> Result<Option<String>, StateError> {
    let state = parse(text)?;
    let Some(record) = Workspaces::of(&state)?.record("w1")? else {
        return Ok(None);
    };
    let Some(claim) = record.claim("app")? else {
        return Ok(None);
    };

    Ok(claim.base()?.map(str::to_owned))
}

#[rstest]
#[case::set(
    r#"{"workspaces":{"w1":{"repos":{"app":{"base":"4-api"}}}}}"#,
    Some("4-api")
)]
#[case::unset(r#"{"workspaces":{"w1":{"repos":{"app":{"branch":"5-fix"}}}}}"#, None)]
#[case::null(r#"{"workspaces":{"w1":{"repos":{"app":{"base":null}}}}}"#, None)]
#[case::no_claim(r#"{"workspaces":{"w1":{"repos":{}}}}"#, None)]
#[case::no_repos(r#"{"workspaces":{"w1":{}}}"#, None)]
#[case::no_workspace(r#"{"workspaces":{}}"#, None)]
fn a_readable_file_gives_the_claims_base(#[case] text: &str, #[case] want: Option<&str>) {
    assert_eq!(base(text).unwrap(), want.map(str::to_owned));
}

#[rstest]
#[case::root("[]", "state.json: expected a mapping, got an array")]
#[case::no_workspaces("{}", "state.json: workspaces is missing, not a mapping")]
#[case::record(
    r#"{"workspaces":{"w1":5}}"#,
    "state.json: workspaces.w1 is a number, not a mapping"
)]
#[case::repos(
    r#"{"workspaces":{"w1":{"repos":"x"}}}"#,
    "state.json: workspaces.w1.repos is a string, not a mapping"
)]
#[case::claim(
    r#"{"workspaces":{"w1":{"repos":{"app":null}}}}"#,
    "state.json: workspaces.w1.repos.app is null, not a mapping"
)]
#[case::base(
    r#"{"workspaces":{"w1":{"repos":{"app":{"base":7}}}}}"#,
    "state.json: workspaces.w1.repos.app.base is a number, not a string"
)]
fn a_malformed_file_says_what_is_wrong(#[case] text: &str, #[case] want: &str) {
    assert_eq!(
        base(text).map_err(|fault| fault.to_string()),
        Err(want.to_owned())
    );
}

#[test]
fn text_that_is_not_json_is_a_syntax_error() {
    assert!(matches!(
        base("{\"workspaces\":"),
        Err(StateError::Syntax(_))
    ));
}

#[rstest]
#[case::set(r#"{"pr":7}"#, Ok(Some(7)))]
#[case::unset("{}", Ok(None))]
#[case::null(r#"{"pr":null}"#, Ok(None))]
#[case::damaged(
    r#"{"pr":"7"}"#,
    Err("state.json: workspaces.w1.repos.app.pr is a string, not a whole number")
)]
fn a_claim_gives_its_pr(#[case] claim: &str, #[case] want: Result<Option<u64>, &str>) {
    let record = parse(&format!(r#"{{"repos":{{"app":{claim}}}}}"#)).unwrap();
    let got = Record::of("w1", &record)
        .and_then(|record| record.claim("app"))
        .and_then(|claim| claim.map(Claim::pr).transpose())
        .map(Option::flatten)
        .map_err(|error| error.to_string());

    assert_eq!(got, want.map_err(str::to_owned));
}
