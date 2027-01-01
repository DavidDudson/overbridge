//! The review search's rows.

use jiff::Timestamp;
use ob_prlist::{Author, Bots, Check, Comment, Request, Review, ReviewerView, Thread, insert_refs};
use serde_json::{Value, json};

use super::{
    Bad, Obj, check_of, ci_of_checks, cut_short, exact, first_error, object, owned, pending_checks,
    shape, text,
};

/// A string member of a review-search node: absent or null is fine, any other type is an error.
fn review_strings(obj: &Obj, keys: &[&str]) -> Result<(), Bad> {
    for key_k in keys {
        if obj
            .get(*key_k)
            .is_some_and(|val| !val.is_string() && !val.is_null())
        {
            return Err(shape());
        }
    }

    Ok(())
}

/// A string-or-absent `login` of an author object that may be null.
fn login_of(author: Option<&Value>) -> Result<Option<String>, Bad> {
    match author {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(arg)) => match arg.get("login") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(string)) => Ok(Some(string.clone())),
            Some(_) => Err(shape()),
        },
        Some(_) => Err(shape()),
    }
}

/// `nodes` of a review-search connection: absent or null is empty.
fn raw_nodes(connection: Option<&Value>) -> Result<Vec<&Value>, Bad> {
    match connection {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(ch)) => match ch.get("nodes") {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(arg)) => Ok(arg.iter().collect()),
            Some(_) => Err(shape()),
        },
        Some(_) => Err(shape()),
    }
}

fn raw_object(val: &Value) -> Result<&Obj, Bad> {
    val.as_object().ok_or_else(shape)
}

/// Whether `me` is named directly, and the teams that are.
fn requested_of(node: &Obj, me: &str) -> Result<(bool, Vec<String>), Bad> {
    let mut direct = false;
    let mut teams = Vec::new();

    for name_n in raw_nodes(node.get("reviewRequests"))? {
        let result = match raw_object(name_n)?.get("requestedReviewer") {
            None | Some(Value::Null) => continue,
            Some(result) => raw_object(result)?,
        };

        review_strings(result, &["login", "slug"])?;

        if let Some(login) = text(result, "login") {
            if !login.is_ascii() || !me.is_ascii() {
                return Err(Bad::Unsupported);
            }
            direct |= login.eq_ignore_ascii_case(me);
        }

        if let Some(slug) = text(result, "slug").filter(|string| !string.is_empty()) {
            let org = match result.get("organization") {
                None | Some(Value::Null) => String::new(),
                Some(Value::Object(obj)) => {
                    review_strings(obj, &["login"])?;
                    owned(obj, "login").unwrap_or_default()
                }
                Some(_) => return Err(shape()),
            };
            let team = format!("{org}/{slug}");

            teams.push(team.strip_prefix('/').unwrap_or(&team).to_owned());
        }
    }

    Ok((direct, teams))
}

fn raw_checks(rollup: &Obj) -> Result<Vec<Check>, Bad> {
    raw_nodes(rollup.get("contexts"))?
        .into_iter()
        .map(|name_n| {
            let name_n = raw_object(name_n)?;

            review_strings(
                name_n,
                &[
                    "name",
                    "context",
                    "conclusion",
                    "state",
                    "detailsUrl",
                    "targetUrl",
                ],
            )?;

            // a null status is allowed, and the node then reads as a finished check run
            if name_n.get("status").is_some_and(|val| !val.is_string()) {
                return Err(Bad::Unsupported);
            }

            Ok(check_of(name_n))
        })
        .collect()
}

/// The head commit's rollup of a review-search node.
fn raw_rollup(node: &Obj) -> Result<Option<&Obj>, Bad> {
    let Some(Value::Object(first)) = raw_nodes(node.get("commits"))?.into_iter().next() else {
        return Ok(None);
    };

    match first.get("commit") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(ch)) => match ch.get("statusCheckRollup") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Object(result)) => Ok(Some(result)),
            Some(_) => Err(shape()),
        },
        Some(_) => Err(shape()),
    }
}

/// The reviews and comments of a review-search node.
fn raw_view(
    bots: Bots,
    node: &Obj,
    checks: Vec<Check>,
    threads: &[Thread],
) -> Result<ReviewerView, Bad> {
    let mut requests = Vec::new();

    for name_n in raw_nodes(node.get("reviewRequests"))? {
        if let Some(Value::Object(result)) = raw_object(name_n)?.get("requestedReviewer")
            && let Some(login) = text(result, "login").filter(|line| !line.is_empty())
        {
            requests.push(Request {
                login: Some(login.to_owned()),
                name: None,
            });
        }
    }
    let mut reviews = Vec::new();

    for name_n in raw_nodes(node.get("latestReviews"))? {
        let name_n = raw_object(name_n)?;

        review_strings(name_n, &["state", "submittedAt", "url"])?;
        reviews.push(Review {
            author: Author {
                login: login_of(name_n.get("author"))?,
                kind: None,
            },
            state: owned(name_n, "state"),
            submitted_at: owned(name_n, "submittedAt"),
            url: owned(name_n, "url"),
        });
    }
    let mut comments = Vec::new();

    for name_n in raw_nodes(node.get("comments"))? {
        let name_n = raw_object(name_n)?;

        review_strings(name_n, &["body", "createdAt", "url"])?;
        comments.push(Comment {
            author: Author {
                login: login_of(name_n.get("author"))?,
                kind: None,
            },
            body: owned(name_n, "body"),
            created_at: owned(name_n, "createdAt"),
            url: owned(name_n, "url"),
        });
    }
    let counts = bots.count_threads(threads);

    Ok(ReviewerView {
        review_requests: requests,
        latest_reviews: reviews,
        comments,
        checks,
        unresolved: counts.unresolved,
    })
}

/// The review threads of a review-search node.
fn raw_threads(node: &Obj) -> Result<Vec<Thread>, Bad> {
    let mut threads = Vec::new();

    for item in raw_nodes(node.get("reviewThreads"))? {
        let item = raw_object(item)?;
        let Some(Value::Bool(resolved)) = item.get("isResolved") else {
            return Err(shape());
        };
        let (login, kind) = match raw_nodes(item.get("comments"))?.into_iter().next() {
            Some(Value::Object(ch)) => (
                login_of(ch.get("author"))?,
                object(ch.get("author")).and_then(|author| owned(author, "__typename")),
            ),
            None | Some(Value::Null) => (None, None),
            Some(_) => return Err(shape()),
        };

        threads.push(Thread {
            resolved: *resolved,
            opener: Author { login, kind },
        });
    }

    Ok(threads)
}

/// Each reviewer's latest review as a row keeps it: who, what they said, when, and the commit they reviewed.
fn reviews_of(node: &Obj) -> Result<Vec<Value>, Bad> {
    let mut out = Vec::new();

    for name_n in raw_nodes(node.get("latestReviews"))? {
        let name_n = raw_object(name_n)?;
        let mut review = Obj::new();

        review.insert(
            "author".into(),
            json!(login_of(name_n.get("author"))?.unwrap_or_default()),
        );
        review.insert(
            "state".into(),
            json!(owned(name_n, "state").unwrap_or_default()),
        );

        if let Some(at) = owned(name_n, "submittedAt").filter(|arg| !arg.is_empty()) {
            review.insert("submittedAt".into(), json!(at));
        }
        let oid = match name_n.get("commit") {
            None | Some(Value::Null) => None,
            Some(Value::Object(ch)) => match ch.get("oid") {
                None | Some(Value::Null) => None,
                Some(Value::String(string)) => Some(string.as_str()),
                Some(_) => return Err(shape()),
            },
            Some(_) => return Err(shape()),
        };

        if let Some(oid) = oid.filter(|obj| !obj.is_empty()) {
            review.insert("commit".into(), json!(oid));
        }
        out.push(Value::Object(review));
    }

    Ok(out)
}

fn insert_thread_counts(bots: Bots, row: &mut Obj, threads: &[Thread]) {
    let counts = bots.count_threads(threads);

    for (key, count) in [("humanThreads", counts.human), ("botThreads", counts.bot)] {
        if count > 0 {
            row.insert(key.into(), json!(count));
        }
    }
}

/// One review-search node as a row.
fn review_row(bots: Bots, node: &Obj, me: &str) -> Result<Value, Bad> {
    review_strings(
        node,
        &[
            "mergeable",
            "reviewDecision",
            "headRefOid",
            "headRefName",
            "baseRefName",
        ],
    )?;
    let (direct, teams) = requested_of(node, me)?;
    let rollup = raw_rollup(node)?;

    if let Some(result) = rollup {
        review_strings(result, &["state"])?;
    }
    let state = rollup.and_then(|result| owned(result, "state"));
    let checks = rollup.map_or(Ok(Vec::new()), raw_checks)?;
    let threads = raw_threads(node)?;
    let view = raw_view(bots, node, checks, &threads)?;
    let url = text(node, "url").ok_or_else(shape)?;
    let repo = object(node.get("repository"))
        .and_then(|result| owned(result, "nameWithOwner"))
        .ok_or_else(shape)?;
    let number = exact(
        node.get("number")
            .and_then(Value::as_number)
            .ok_or_else(shape)?,
    )?;
    let Some(Value::Bool(draft)) = node.get("isDraft") else {
        return Err(shape());
    };
    let is_direct = direct || teams.is_empty();
    let mut row = Obj::new();

    row.insert("repo".into(), json!(repo));
    row.insert("number".into(), json!(number));
    row.insert(
        "title".into(),
        json!(text(node, "title").ok_or_else(shape)?),
    );
    row.insert("url".into(), json!(url));
    row.insert(
        "author".into(),
        json!(login_of(node.get("author"))?.unwrap_or_default()),
    );
    row.insert("draft".into(), json!(draft));
    row.insert(
        "updatedAt".into(),
        json!(text(node, "updatedAt").ok_or_else(shape)?),
    );
    let ci = ci_of_checks(bots, state.as_deref(), &view.checks);
    row.insert("ci".into(), json!(ci));
    row.insert(
        "bots".into(),
        Value::Array(bots.statuses(&view, url, Timestamp::now())),
    );
    row.insert(
        "group".into(),
        json!(if is_direct { "direct" } else { "team" }),
    );

    if let Some(val) = text(node, "headRefOid").filter(|val| !val.is_empty()) {
        row.insert("head".into(), json!(val));
    }

    if rollup.is_some_and(|result| cut_short(result.get("contexts"), "hasNextPage")) {
        row.insert("checksCut".into(), json!(true));
    }

    if ci == "pending" && state.as_deref() == Some("PENDING") {
        row.insert("pending".into(), json!(pending_checks(bots, &view.checks)));
    }

    for (key, from) in [
        ("mergeable", "mergeable"),
        ("branch", "headRefName"),
        ("base", "baseRefName"),
    ] {
        if let Some(val) = text(node, from).filter(|val| !val.is_empty()) {
            row.insert(key.into(), json!(val));
        }
    }

    match node.get("isCrossRepository") {
        None | Some(Value::Null | Value::Bool(false)) => {}
        Some(Value::Bool(true)) => {
            row.insert("crossRepo".into(), json!(true));
        }
        Some(_) => return Err(shape()),
    }

    if let Some(val) = text(node, "reviewDecision").filter(|val| !val.is_empty()) {
        row.insert("decision".into(), json!(val));
    }

    if !is_direct {
        row.insert("via".into(), json!(teams.join(", ")));
    }
    insert_thread_counts(bots, &mut row, &threads);
    insert_refs(&mut row, node);
    let reviews = reviews_of(node)?;

    if !reviews.is_empty() {
        row.insert("reviews".into(), Value::Array(reviews));
    }

    Ok(Value::Object(row))
}

/// Rows from one review detail reply.
///
/// # Errors
///
/// Returns [`Bad::Unsupported`] when the reply is not JSON or a node has an unexpected shape, and [`Bad::Error`] when the reply has no pull requests or a row cannot be built.
pub fn rows_from_reviews(bots: Bots, out: &str, me: &str) -> Result<Vec<Value>, Bad> {
    let Ok(body) = serde_json::from_str::<Value>(out) else {
        return Err(Bad::Unsupported);
    };
    let Some(list) = body
        .get("data")
        .and_then(|dir| dir.get("nodes"))
        .and_then(Value::as_array)
    else {
        return Err(Bad::Error(
            first_error(&body).unwrap_or_else(|| "GitHub reply had no PRs".to_owned()),
        ));
    };
    let mut rows = Vec::new();

    for name_n in list.iter().filter(|name_n| !name_n.is_null()) {
        let name_n = raw_object(name_n)?;
        let numbered = matches!(name_n.get("number"), Some(Value::Number(_)));
        let repository = name_n
            .get("repository")
            .is_some_and(|result| !result.is_null());

        if numbered && repository {
            rows.push(review_row(bots, name_n, me)?);
        }
    }

    Ok(rows)
}
