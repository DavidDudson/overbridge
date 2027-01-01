//! Writes to a Jira ticket's fields and labels: on claim or filing, and for an estimate. Only a blank field is
//! written, one at a time, so one Jira refuses does not hold back the rest.

use serde_json::{Value, json};

use super::jira_sync::{JiraApi, Method};

/// The configured value that stands for the board's active sprint.
const ACTIVE_SPRINT: &str = "active-sprint";

const fn blank(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.as_str().is_empty(),
        Some(Value::Array(rows)) => rows.is_empty(),
        Some(_) => false,
    }
}

fn ids(reply: &Value) -> Vec<u64> {
    reply
        .get("values")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| row.get("id")?.as_u64())
        .collect()
}

/// The active sprint of the project's scrum board; with several boards, of `picked`, the one jira-cli is set up with.
fn active_sprint(api: &dyn JiraApi, project: &str, picked: Option<u64>) -> Result<u64, String> {
    let path = format!("/rest/agile/1.0/board?projectKeyOrId={project}&type=scrum,simple");
    let boards = ids(&api.call(Method::Get, &path, None)?);
    let board = match boards.as_slice() {
        [only] => *only,
        _ => picked
            .filter(|picked| boards.contains(picked))
            .ok_or_else(|| {
                format!(
                    "{project} has {} scrum boards; pick one with jira init",
                    boards.len()
                )
            })?,
    };
    let path = format!("/rest/agile/1.0/board/{board}/sprint?state=active");

    ids(&api.call(Method::Get, &path, None)?)
        .first()
        .copied()
        .ok_or_else(|| format!("board {board} has no active sprint"))
}

/// Give the ticket the `fields` and `labels` of the `sync` block.
///
/// The answer names each one left unset and why;
/// the error means a write did not get through, or the ticket could not be read, so the caller tries again.
///
/// # Errors
/// A write did not get through, or the ticket could not be read.
pub(crate) fn fill(
    api: &dyn JiraApi,
    key: &str,
    sync: &Value,
    board: Option<u64>,
) -> Result<Vec<String>, String> {
    let issue = format!("/rest/api/2/issue/{key}");
    let labels: Vec<Value> = sync
        .get("labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|label| json!({"add": label}))
        .collect();

    // an added label keeps the ones the ticket has
    let refused_labels = if labels.is_empty() {
        None
    } else {
        let body = json!({"update": {"labels": labels}});

        refusal("labels", api.call(Method::Put, &issue, Some(&body)))?
    };
    let Some(wanted) = sync.get("fields").and_then(Value::as_object) else {
        return Ok(refused_labels.into_iter().collect());
    };
    let held = api.call(Method::Get, &issue, None)?;
    let project = held
        .pointer("/fields/project/key")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let set = |id: &str, value: &Value| {
        let value = if value.as_str() == Some(ACTIVE_SPRINT) {
            json!(active_sprint(api, project, board)?)
        } else {
            value.clone()
        };
        let body = json!({"fields": {id: value}});

        api.call(Method::Put, &issue, Some(&body))
    };
    let skipped = wanted
        .iter()
        .filter(|(id, _)| {
            blank(
                held.get("fields")
                    .and_then(|fields| fields.get(id.as_str())),
            )
        })
        .filter_map(|(id, value)| refusal(id, set(id, value)).transpose());

    refused_labels.map(Ok).into_iter().chain(skipped).collect()
}

/// What to report for a write Jira turned down. A request that did not get through is an error, to be sent again.
fn refusal(what: &str, answer: Result<Value, String>) -> Result<Option<String>, String> {
    match answer {
        Ok(_) => Ok(None),
        Err(why) if transient(&why) => Err(why),
        Err(why) => Ok(Some(format!("{what}: {why}"))),
    }
}

/// Whether Jira never answered, or answered that it cannot just now.
fn transient(why: &str) -> bool {
    why.strip_prefix("jira: HTTP ").map_or_else(
        || why.starts_with("jira: the request failed"),
        |status| status.starts_with("429") || status.starts_with('5'),
    )
}

/// Whether two field values say the same estimate, so `5` and `5.0` do.
fn same_estimate(held: &Value, value: &Value) -> bool {
    held.as_f64().zip(value.as_f64()).map_or_else(
        || held == value,
        |(held, value)| (held - value).abs() < f64::EPSILON,
    )
}

/// Write `estimate` to the ticket's `field` when that is blank; another value there is answered beside the new one.
///
/// # Errors
/// The ticket could not be read or written.
pub(crate) fn write_estimate(
    api: &dyn JiraApi,
    key: &str,
    field: &str,
    estimate: &str,
) -> Result<Value, String> {
    let issue = format!("/rest/api/2/issue/{key}");
    let value = serde_json::from_str::<Value>(estimate)
        .ok()
        .filter(Value::is_number)
        .unwrap_or_else(|| Value::from(estimate));
    let read = api.call(Method::Get, &issue, None)?;
    let held = read.get("fields").and_then(|fields| fields.get(field));

    if let Some(held) = held.filter(|held| !blank(Some(held))) {
        return Ok(json!({
            "field": field,
            "estimate": value,
            "existing": held,
            "written": false,
            "differs": !same_estimate(held, &value),
        }));
    }
    let body = json!({"fields": {field: value}});

    api.call(Method::Put, &issue, Some(&body))?;

    Ok(json!({"field": field, "estimate": value, "written": true}))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// A ticket with a priority set; it refuses a write to `team`.
    #[derive(Default)]
    struct Fake {
        writes: RefCell<Vec<String>>,
        boards: Vec<u64>,
    }

    impl Fake {
        fn read(&self, asked: &str) -> Value {
            if asked == "/rest/api/2/issue/ENG-1" {
                return json!({"fields": {
                    "project": {"key": "ENG"}, "priority": {"name": "Low"}, "sprint": null, "team": [], "points": 5,
                }});
            }

            if asked.contains("/sprint?") {
                return json!({"values": [{"id": 41}]});
            }
            let boards: Vec<Value> = self.boards.iter().map(|id| json!({"id": id})).collect();

            json!({"values": boards})
        }
    }

    impl JiraApi for Fake {
        fn call(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
            if method == Method::Get {
                return Ok(self.read(path));
            }
            let body = body.cloned().unwrap_or_default();

            if body.pointer("/fields/team").is_some() || body.to_string().contains("locked") {
                return Err("jira: HTTP 400 no".to_owned());
            }

            if body.pointer("/fields/flaky").is_some() {
                return Err("jira: HTTP 503".to_owned());
            }
            self.writes.borrow_mut().push(body.to_string());

            Ok(Value::Null)
        }
    }

    #[test]
    fn writes_blank_fields_appends_labels_and_reports_a_refusal() {
        let fake = Fake {
            boards: vec![3],
            ..Fake::default()
        };
        let sync = json!({
            "labels": ["agent"],
            "fields": {"priority": {"name": "High"}, "team": "a", "sprint": "active-sprint"},
        });

        let skipped = fill(&fake, "ENG-1", &sync, None).unwrap();

        assert_eq!(skipped, ["team: jira: HTTP 400 no"]);
        assert_eq!(
            *fake.writes.borrow(),
            [
                r#"{"update":{"labels":[{"add":"agent"}]}}"#,
                r#"{"fields":{"sprint":41}}"#
            ]
        );
    }

    #[rstest]
    #[case::blank_is_written("sprint", "8", json!({"field": "sprint", "estimate": 8, "written": true}), 1)]
    #[case::another_value_is_reported(
        "points",
        "8",
        json!({"field": "points", "estimate": 8, "existing": 5, "written": false, "differs": true}),
        0
    )]
    #[case::the_same_value_is_not_a_difference(
        "points",
        "5.0",
        json!({"field": "points", "estimate": 5.0, "existing": 5, "written": false, "differs": false}),
        0
    )]
    fn writes_an_estimate_only_to_a_blank_field(
        #[case] field: &str,
        #[case] value: &str,
        #[case] answer: Value,
        #[case] writes: usize,
    ) {
        let fake = Fake::default();

        assert_eq!(
            write_estimate(&fake, "ENG-1", field, value).unwrap(),
            answer
        );
        assert_eq!(fake.writes.borrow().len(), writes);
    }

    #[test]
    fn a_refused_label_still_writes_the_fields() {
        let fake = Fake::default();
        let sync = json!({"labels": ["locked"], "fields": {"sprint": 7}});

        let skipped = fill(&fake, "ENG-1", &sync, None).unwrap();

        assert_eq!(skipped, ["labels: jira: HTTP 400 no"]);
        assert_eq!(*fake.writes.borrow(), [r#"{"fields":{"sprint":7}}"#]);
    }

    #[test]
    fn a_write_jira_could_not_take_is_an_error_to_retry() {
        let sync = json!({"fields": {"flaky": "a"}});

        let why = fill(&Fake::default(), "ENG-1", &sync, None).unwrap_err();

        assert_eq!(why, "jira: HTTP 503");
    }

    #[test]
    fn several_boards_need_the_one_jira_cli_picked() {
        let fake = Fake {
            boards: vec![3, 4],
            ..Fake::default()
        };
        let sync = json!({"fields": {"sprint": "active-sprint"}});

        let skipped = fill(&fake, "ENG-1", &sync, Some(9)).unwrap();

        assert_eq!(
            skipped,
            ["sprint: ENG has 2 scrum boards; pick one with jira init"]
        );
        assert_eq!(fill(&fake, "ENG-1", &sync, Some(4)).unwrap(), [""; 0]);
    }
}
