//! The `prs` decorators, over both cached PR lists.

use ob_env::Env;
use ob_view::worklist::Decor;
use serde_json::{Map, Value, json};
use sha1::{Digest as _, Sha1};

use crate::decorate_list;
use crate::ticket_decor::{read_records, served};

/// The fields whose change runs a decorator again.
const KEYED: [&str; 7] = [
    "table", "url", "title", "draft", "head", "decision", "reviews",
];
/// What a decorator is told of a row beside those.
const TOLD: [&str; 3] = ["repo", "number", "author"];

fn rows_of(list: Option<&Value>) -> impl Iterator<Item = &Value> {
    list.and_then(|held| held.get("rows")?.as_array())
        .into_iter()
        .flatten()
}

fn pr_of(table: &str, row: &Value) -> Value {
    let kept = TOLD
        .iter()
        .chain(&KEYED)
        .filter_map(|field| {
            let value = row.get(*field)?;
            let empty = value.as_str() == Some("") || value.as_array().is_some_and(Vec::is_empty);

            (!empty && !value.is_null()).then(|| ((*field).to_owned(), value.clone()))
        })
        .chain([("table".to_owned(), json!(table))]);

    Value::Object(kept.collect())
}

/// What a decorator reads on stdin: your PRs, then the reviews asked of you.
fn prs_input(mine: Option<&Value>, reviews: Option<&Value>) -> Value {
    let asked =
        rows_of(reviews).filter(|row| row.get("reviewRequested") != Some(&Value::Bool(false)));
    let prs: Vec<Value> = rows_of(mine)
        .map(|row| pr_of("mine", row))
        .chain(asked.map(|row| pr_of("reviews", row)))
        .collect();
    let viewer = [mine, reviews]
        .into_iter()
        .find_map(|list| list?.get("login")?.as_str())
        .filter(|login| !login.is_empty());

    viewer.map_or_else(
        || json!({ "prs": prs }),
        |viewer| json!({ "viewer": viewer, "prs": prs }),
    )
}

/// A push, review, draft flip or new title changes it; a reorder does not.
fn prs_key(input: &Value) -> String {
    let mut rows: Vec<String> = input
        .get("prs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|pr| {
            let kept: Map<String, Value> = KEYED
                .iter()
                .filter_map(|field| Some(((*field).to_owned(), pr.get(*field)?.clone())))
                .collect();

            Value::Object(kept).to_string()
        })
        .collect();
    rows.sort_unstable();
    let whole = json!([input.get("viewer"), rows]);

    ob_fs::hex(&Sha1::digest(whole.to_string().as_bytes()))
}

/// Rows are keyed by PR URL. None when no decorator names `prs` or neither list has a row.
#[must_use]
pub fn pr_decor(
    env: &Env,
    own: &[String],
    mine: Option<&Value>,
    reviews: Option<&Value>,
) -> Option<Decor> {
    rows_of(mine).chain(rows_of(reviews)).next()?;

    decorate_list(env, own, "prs", &|| {
        let input = prs_input(mine, reviews);
        let key = prs_key(&input);
        (input, key)
    })
    .map(|records| served(read_records(&records)))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_decorator_reads_both_lists_and_their_key_follows_a_push_not_an_order() {
        let mine = json!({"login": "me", "rows": [
            {"repo": "app", "number": 1, "url": "u1", "title": "a", "author": "me", "draft": false, "head": ""},
            {"repo": "app", "number": 2, "url": "u2", "title": "b", "author": "me", "draft": true},
        ]});
        let reviews = json!({"rows": [
            {"url": "u3", "reviews": [{"author": "me", "commit": "c"}]},
            {"url": "u4", "reviewRequested": false},
        ]});

        let input = prs_input(Some(&mine), Some(&reviews));

        assert_eq!(
            input,
            json!({"viewer": "me", "prs": [
                {"table": "mine", "repo": "app", "number": 1, "url": "u1", "title": "a", "author": "me", "draft": false},
                {"table": "mine", "repo": "app", "number": 2, "url": "u2", "title": "b", "author": "me", "draft": true},
                {"table": "reviews", "url": "u3", "reviews": [{"author": "me", "commit": "c"}]},
            ]})
        );
        let turned =
            json!({"viewer": "me", "prs": [input["prs"][2], input["prs"][1], input["prs"][0]]});
        let mut pushed = input.clone();
        pushed["prs"][0]["head"] = json!("abc");
        assert_eq!(prs_key(&turned), prs_key(&input));
        assert_ne!(prs_key(&pushed), prs_key(&input));
    }
}
