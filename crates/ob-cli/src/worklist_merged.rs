use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::worklist_board::Ctx;
use crate::worklist_pr::{LIGHT_FIELDS, MAX_PAGES, PAGE, nodes, repository_of, text};

pub(crate) fn merged_connection(name: &str, after: &str) -> String {
    format!(
        "{name}:pullRequests(states:MERGED,first:{PAGE},orderBy:{{field:UPDATED_AT,direction:DESC}}{after}){{pageInfo{{hasNextPage endCursor}} nodes{{{LIGHT_FIELDS}}}}}"
    )
}

pub(crate) fn prefixed(ctx: &Ctx<'_>, slug: &str, recent: &Value) -> Result<Vec<Value>, String> {
    let key = format!("merged-heads:{slug}");
    let stored: Value = ctx
        .values
        .stored(&key)
        .and_then(|stored| serde_json::from_str(&stored).ok())
        .unwrap_or_default();
    let since = text(&stored, "/upTo");
    let newest = text(recent, "/nodes/0/updatedAt").or_else(|| since.clone());
    let mut kept: BTreeMap<u64, Value> = nodes(&stored, "/pulls")
        .filter_map(|pr| Some((pr.get("number")?.as_u64()?, pr.clone())))
        .collect();
    let mut page = recent.clone();

    for _ in 0..MAX_PAGES {
        let mut reached = false;

        for pr in nodes(&page, "/nodes") {
            reached |= since.is_some() && text(pr, "/updatedAt") <= since;

            if let Some(number) = pr.get("number").and_then(Value::as_u64)
                && pr.get("isCrossRepository") != Some(&Value::Bool(true))
                && text(pr, "/headRefName").is_some_and(|head| head.contains('/'))
            {
                kept.insert(number, pr.clone());
            }
        }
        let more = page.pointer("/pageInfo/hasNextPage") == Some(&Value::Bool(true));
        let Some(cursor) = text(&page, "/pageInfo/endCursor").filter(|_| more && !reached) else {
            break;
        };
        let older = merged_connection("older", &format!(",after:{}", Value::String(cursor)));

        page = repository_of(
            ctx,
            slug,
            "merged pull requests",
            &format!(
                "query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{older}}}}}"
            ),
        )?
        .get("older")
        .cloned()
        .unwrap_or_default();
    }
    let pulls: Vec<Value> = kept.into_values().collect();

    ctx.values.store(
        &key,
        &json!({ "upTo": newest, "pulls": pulls }).to_string(),
        (ctx.now)(),
    );

    Ok(pulls)
}
