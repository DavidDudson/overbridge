use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::worklist_board::Ctx;
use crate::worklist_pr::{LIGHT_FIELDS, MAX_PAGES, PAGE, nodes, repository_of, text};

pub(crate) fn merged_connection(name: &str, after: &str) -> String {
    format!(
        "{name}:pullRequests(states:MERGED,first:{PAGE},orderBy:{{field:UPDATED_AT,direction:DESC}}{after}){{pageInfo{{hasNextPage endCursor}} nodes{{{LIGHT_FIELDS}}}}}"
    )
}

pub(crate) fn prefixed(ctx: &Ctx<'_>, slug: &str, recent: &Value) -> (Vec<Value>, Option<String>) {
    let key = format!("merged-heads:{slug}");
    let stored: Value = ctx
        .values
        .stored(&key)
        .and_then(|stored| serde_json::from_str(&stored).ok())
        .unwrap_or_default();
    let since = text(&stored, "/upTo");
    let resume = text(&stored, "/cursor");
    let newest = match resume {
        Some(_) => text(&stored, "/newest"),
        None => text(recent, "/nodes/0/updatedAt").or_else(|| since.clone()),
    };
    let mut kept: BTreeMap<u64, Value> = nodes(&stored, "/pulls")
        .filter_map(|pr| Some((pr.get("number")?.as_u64()?, pr.clone())))
        .collect();

    keep(&mut kept, recent);
    let mut next = resume.or_else(|| older_cursor(recent, since.as_deref()));
    let mut failure = None;

    for _ in 0..MAX_PAGES {
        let Some(cursor) = next.take() else {
            break;
        };

        match older_page(ctx, slug, &cursor) {
            Ok(page) => {
                keep(&mut kept, &page);
                next = older_cursor(&page, since.as_deref());
            }
            Err(why) => {
                failure = Some(why);
                next = Some(cursor);
                break;
            }
        }
    }
    let pulls: Vec<Value> = kept.into_values().collect();
    let state = next
        .filter(|_| failure.is_some() || since.is_some())
        .map_or_else(
            || json!({ "upTo": newest, "pulls": pulls }),
            |cursor| json!({ "upTo": since, "newest": newest, "cursor": cursor, "pulls": pulls }),
        );

    ctx.values.store(&key, &state.to_string(), (ctx.now)());

    (pulls, failure)
}

fn keep(kept: &mut BTreeMap<u64, Value>, page: &Value) {
    for pr in nodes(page, "/nodes") {
        if let Some(number) = pr.get("number").and_then(Value::as_u64)
            && pr.get("isCrossRepository") != Some(&Value::Bool(true))
            && let Some(head) = text(pr, "/headRefName").filter(|head| has_prefixed_key(head))
        {
            let slim = json!({ "number": number, "url": pr.get("url"), "state": "MERGED", "headRefName": head,
                "updatedAt": pr.get("updatedAt") });

            kept.insert(number, slim);
        }
    }
}

fn has_prefixed_key(head: &str) -> bool {
    head.match_indices('-').any(|(at, _)| {
        let (before, after) = head.split_at(at);
        let project = before
            .rsplit(|ch: char| !ch.is_ascii_alphanumeric())
            .next()
            .unwrap_or_default();

        project.len() < before.len()
            && project.starts_with(|ch: char| ch.is_ascii_alphabetic())
            && after
                .trim_start_matches('-')
                .starts_with(|ch: char| ch.is_ascii_digit())
    })
}

fn older_cursor(page: &Value, since: Option<&str>) -> Option<String> {
    let reached = since.is_some_and(|since| {
        nodes(page, "/nodes").any(|pr| text(pr, "/updatedAt").is_some_and(|at| *at <= *since))
    });
    let more = page.pointer("/pageInfo/hasNextPage") == Some(&Value::Bool(true));

    text(page, "/pageInfo/endCursor").filter(|_| more && !reached)
}

fn older_page(ctx: &Ctx<'_>, slug: &str, cursor: &str) -> Result<Value, String> {
    let older = merged_connection(
        "older",
        &format!(",after:{}", Value::String(cursor.to_owned())),
    );
    let repository = repository_of(
        ctx,
        slug,
        "merged PRs",
        &format!(
            "query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{older}}}}}"
        ),
    )?;

    Ok(repository.get("older").cloned().unwrap_or_default())
}
