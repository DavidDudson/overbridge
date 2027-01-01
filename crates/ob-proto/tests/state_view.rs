//! The tolerant read view against good, partial and malformed files.

use ob_proto::state_view::{Record, StateError, Workspaces, parse};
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

#[test]
fn a_record_taken_out_of_the_state_reads_its_claims_and_names_itself() {
    let state = parse(r#"{"repos":{"app":7}}"#).unwrap();
    let record = Record::new("w1", state.as_object().unwrap());

    assert_eq!(
        (
            record.repo_names(),
            record.claims().unwrap_err().to_string()
        ),
        (
            Some(vec!["app"]),
            "state.json: workspaces.w1.repos.app is a number, not a mapping".to_owned()
        )
    );
}

fn prs(text: &str) -> Result<Vec<Option<u64>>, StateError> {
    let state = parse(text)?;
    let mut found = Vec::new();

    for record in Workspaces::of(&state)?.all()? {
        for claim in record.claims()? {
            found.push(claim.pr()?);
        }
    }

    Ok(found)
}

#[rstest]
#[case::recorded(
    r#"{"workspaces":{"a":{"repos":{"app":{"pr":3},"lib":{"pr":null},"doc":{}}}}}"#,
    Ok(vec![Some(3), None, None])
)]
#[case::not_a_number(
    r#"{"workspaces":{"a":{"repos":{"app":{"pr":"3"}}}}}"#,
    Err("state.json: workspaces.a.repos.app.pr is a string, not a PR number")
)]
#[case::one_bad_record_fails_the_list(
    r#"{"workspaces":{"a":{},"b":7}}"#,
    Err("state.json: workspaces.b is a number, not a mapping")
)]
fn every_record_and_its_pr_number_are_read(
    #[case] text: &str,
    #[case] want: Result<Vec<Option<u64>>, &str>,
) {
    assert_eq!(
        prs(text).map_err(|fault| fault.to_string()),
        want.map_err(str::to_owned)
    );
}

#[test]
fn a_claim_gives_its_fields_as_written() {
    let state =
        parse(r#"{"workspaces":{"w1":{"repos":{"app":{"reboundFrom":{"pr":3}}}}}}"#).unwrap();
    let record = Workspaces::of(&state).unwrap().find("w1").unwrap();
    let claim = record.claim("app").unwrap().unwrap();

    assert_eq!(
        claim.fields().get("reboundFrom"),
        Some(&serde_json::json!({"pr": 3}))
    );
}

#[rstest]
#[case::number(r#"{"pr":7}"#, Ok(Some(7)))]
#[case::unset("{}", Ok(None))]
#[case::text(
    r#"{"pr":"7"}"#,
    Err("state.json: workspaces.w1.repos.app.pr is a string, not a PR number")
)]
#[case::negative(
    r#"{"pr":-1}"#,
    Err("state.json: workspaces.w1.repos.app.pr is a number, not a PR number")
)]
fn a_claims_pr_is_a_whole_number(#[case] claim: &str, #[case] want: Result<Option<u64>, &str>) {
    let state = parse(&format!(
        r#"{{"workspaces":{{"w1":{{"repos":{{"app":{claim}}}}}}}}}"#
    ))
    .unwrap();
    let record = Workspaces::of(&state)
        .unwrap()
        .record("w1")
        .unwrap()
        .unwrap();
    let found = record.claim("app").unwrap().unwrap().pr();

    assert_eq!(
        found.map_err(|fault| fault.to_string()),
        want.map_err(str::to_owned)
    );
}
