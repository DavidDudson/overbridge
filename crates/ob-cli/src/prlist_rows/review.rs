//! The review search's rows: the twin of `src/review-batch.ts`.

use serde_json::{Value, json};

use super::{
    Author, Bad, Check, Comment, Obj, Request, Review, Thread, View, check_of, ci_from_rollup,
    count_threads, cut_short, exact, object, owned, pending_checks, reviewer_statuses, text,
};

fn review_strings(o: &Obj, keys: &[&str]) -> Result<(), Bad> {
    for k in keys {
        if o.get(*k).is_some_and(|v| !v.is_string() && !v.is_null()) {
            return Err(Bad::Unsupported);
        }
    }

    Ok(())
}

/// A string-or-absent `login` of an author object that may be null.
fn login_of(author: Option<&Value>) -> Result<Option<String>, Bad> {
    match author {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(a)) => match a.get("login") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(Bad::Unsupported),
        },
        Some(_) => Err(Bad::Unsupported),
    }
}

/// `nodes` of a review-search connection: absent or null is empty.
fn raw_nodes(connection: Option<&Value>) -> Result<Vec<&Value>, Bad> {
    match connection {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(c)) => match c.get("nodes") {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(a)) => Ok(a.iter().collect()),
            Some(_) => Err(Bad::Unsupported),
        },
        Some(_) => Err(Bad::Unsupported),
    }
}

pub(super) fn raw_object(v: &Value) -> Result<&Obj, Bad> {
    v.as_object().ok_or(Bad::Unsupported)
}

/// `requestedOf`: whether `me` is named directly, and the teams that are.
fn requested_of(node: &Obj, me: &str) -> Result<(bool, Vec<String>), Bad> {
    let mut direct = false;
    let mut teams = Vec::new();

    for n in raw_nodes(node.get("reviewRequests"))? {
        let r = match raw_object(n)?.get("requestedReviewer") {
            None | Some(Value::Null) => continue,
            Some(r) => raw_object(r)?,
        };

        review_strings(r, &["login", "slug"])?;

        if let Some(login) = text(r, "login") {
            if !login.is_ascii() || !me.is_ascii() {
                return Err(Bad::Unsupported);
            }
            direct |= login.eq_ignore_ascii_case(me);
        }

        if let Some(slug) = text(r, "slug").filter(|s| !s.is_empty()) {
            let org = match r.get("organization") {
                None | Some(Value::Null) => String::new(),
                Some(Value::Object(o)) => {
                    review_strings(o, &["login"])?;
                    owned(o, "login").unwrap_or_default()
                }
                Some(_) => return Err(Bad::Unsupported),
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
        .map(|n| {
            let n = raw_object(n)?;

            review_strings(
                n,
                &[
                    "name",
                    "context",
                    "conclusion",
                    "state",
                    "detailsUrl",
                    "targetUrl",
                ],
            )?;

            // a null status is defined to TypeScript, which then reads it as a finished check run
            if n.get("status").is_some_and(|v| !v.is_string()) {
                return Err(Bad::Unsupported);
            }

            Ok(check_of(n))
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
        Some(Value::Object(c)) => match c.get("statusCheckRollup") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Object(r)) => Ok(Some(r)),
            Some(_) => Err(Bad::Unsupported),
        },
        Some(_) => Err(Bad::Unsupported),
    }
}

/// The reviews and comments of a review-search node.
fn raw_view(node: &Obj, checks: Vec<Check>, threads: &[Thread]) -> Result<View, Bad> {
    let mut requests = Vec::new();

    for n in raw_nodes(node.get("reviewRequests"))? {
        if let Some(Value::Object(r)) = raw_object(n)?.get("requestedReviewer")
            && let Some(login) = text(r, "login").filter(|l| !l.is_empty())
        {
            requests.push(Request {
                login: Some(login.to_owned()),
                name: None,
            });
        }
    }
    let mut reviews = Vec::new();

    for n in raw_nodes(node.get("latestReviews"))? {
        let n = raw_object(n)?;

        review_strings(n, &["state", "submittedAt", "url"])?;
        reviews.push(Review {
            author: Author {
                login: login_of(n.get("author"))?,
                kind: None,
            },
            state: owned(n, "state"),
            submitted_at: owned(n, "submittedAt"),
            url: owned(n, "url"),
        });
    }
    let mut comments = Vec::new();

    for n in raw_nodes(node.get("comments"))? {
        let n = raw_object(n)?;

        review_strings(n, &["body", "createdAt", "url"])?;
        comments.push(Comment {
            author: Author {
                login: login_of(n.get("author"))?,
                kind: None,
            },
            body: owned(n, "body"),
            created_at: owned(n, "createdAt"),
            url: owned(n, "url"),
        });
    }
    let counts = count_threads(threads);

    Ok(View {
        requests,
        reviews,
        comments,
        checks,
        copilot_threads: counts.copilot,
        rabbit_threads: counts.rabbit,
    })
}

/// The review threads of a review-search node.
fn raw_threads(node: &Obj) -> Result<Vec<Thread>, Bad> {
    let mut threads = Vec::new();

    for t in raw_nodes(node.get("reviewThreads"))? {
        let t = raw_object(t)?;
        let Some(Value::Bool(resolved)) = t.get("isResolved") else {
            return Err(Bad::Unsupported);
        };
        let login = match raw_nodes(t.get("comments"))?.into_iter().next() {
            Some(Value::Object(c)) => login_of(c.get("author"))?,
            None | Some(Value::Null) => None,
            Some(_) => return Err(Bad::Unsupported),
        };

        threads.push(Thread {
            resolved: *resolved,
            login: login.unwrap_or_default(),
            kind: None,
        });
    }

    Ok(threads)
}

/// `reviewsOf`: each reviewer's latest review as a row keeps it: who, what they said, when, and the commit they reviewed.
fn reviews_of(node: &Obj) -> Result<Vec<Value>, Bad> {
    let mut out = Vec::new();

    for n in raw_nodes(node.get("latestReviews"))? {
        let n = raw_object(n)?;
        let mut review = Obj::new();

        review.insert(
            "author".into(),
            json!(login_of(n.get("author"))?.unwrap_or_default()),
        );
        review.insert("state".into(), json!(owned(n, "state").unwrap_or_default()));

        if let Some(at) = owned(n, "submittedAt").filter(|a| !a.is_empty()) {
            review.insert("submittedAt".into(), json!(at));
        }
        let oid = match n.get("commit") {
            None | Some(Value::Null) => None,
            Some(Value::Object(c)) => match c.get("oid") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.as_str()),
                Some(_) => return Err(Bad::Unsupported),
            },
            Some(_) => return Err(Bad::Unsupported),
        };

        if let Some(oid) = oid.filter(|o| !o.is_empty()) {
            review.insert("commit".into(), json!(oid));
        }
        out.push(Value::Object(review));
    }

    Ok(out)
}

/// `rowFromNode`: one review-search node as a row.
pub(super) fn review_row(node: &Obj, me: &str) -> Result<Value, Bad> {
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

    if let Some(r) = rollup {
        review_strings(r, &["state"])?;
    }
    let state = rollup.and_then(|r| owned(r, "state"));
    let checks = rollup.map_or(Ok(Vec::new()), raw_checks)?;
    let view = raw_view(node, checks, &raw_threads(node)?)?;
    let url = text(node, "url").ok_or(Bad::Unsupported)?;
    let repo = object(node.get("repository"))
        .and_then(|r| owned(r, "nameWithOwner"))
        .ok_or(Bad::Unsupported)?;
    let number = exact(
        node.get("number")
            .and_then(Value::as_number)
            .ok_or(Bad::Unsupported)?,
    )?;
    let Some(Value::Bool(draft)) = node.get("isDraft") else {
        return Err(Bad::Unsupported);
    };
    let is_direct = direct || teams.is_empty();
    let mut row = Obj::new();

    row.insert("repo".into(), json!(repo));
    row.insert("number".into(), json!(number));
    row.insert(
        "title".into(),
        json!(text(node, "title").ok_or(Bad::Unsupported)?),
    );
    row.insert("url".into(), json!(url));
    row.insert(
        "author".into(),
        json!(login_of(node.get("author"))?.unwrap_or_default()),
    );
    row.insert("draft".into(), json!(draft));
    row.insert(
        "updatedAt".into(),
        json!(text(node, "updatedAt").ok_or(Bad::Unsupported)?),
    );
    row.insert("ci".into(), json!(ci_from_rollup(state.as_deref())));
    row.insert("bots".into(), Value::Array(reviewer_statuses(&view, url)?));
    row.insert(
        "group".into(),
        json!(if is_direct { "direct" } else { "team" }),
    );

    if let Some(v) = text(node, "headRefOid").filter(|v| !v.is_empty()) {
        row.insert("head".into(), json!(v));
    }

    if rollup.is_some_and(|r| cut_short(r.get("contexts"), "hasNextPage")) {
        row.insert("checksCut".into(), json!(true));
    }

    if state.as_deref() == Some("PENDING") {
        row.insert("pending".into(), json!(pending_checks(&view.checks)));
    }

    for (key, from) in [
        ("mergeable", "mergeable"),
        ("branch", "headRefName"),
        ("base", "baseRefName"),
    ] {
        if let Some(v) = text(node, from).filter(|v| !v.is_empty()) {
            row.insert(key.into(), json!(v));
        }
    }

    match node.get("isCrossRepository") {
        None | Some(Value::Null | Value::Bool(false)) => {}
        Some(Value::Bool(true)) => {
            row.insert("crossRepo".into(), json!(true));
        }
        Some(_) => return Err(Bad::Unsupported),
    }

    if let Some(v) = text(node, "reviewDecision").filter(|v| !v.is_empty()) {
        row.insert("decision".into(), json!(v));
    }

    if !is_direct {
        row.insert("via".into(), json!(teams.join(", ")));
    }
    let reviews = reviews_of(node)?;

    if !reviews.is_empty() {
        row.insert("reviews".into(), Value::Array(reviews));
    }

    Ok(Value::Object(row))
}
