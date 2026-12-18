//! The one-point PR list probe (port of `src/prlist-probe.ts`): a cheap read of each listed PR's URL, update time and CI
//! state, so a refresh skips the costly full read while the list is unchanged. The searches are the ones the full read runs
//! (`searchQuery` in `src/prs-refresh.ts`, `searchString` in `src/review-batch.ts`).

use serde_json::{Value, json};

use crate::bulk::GraphQl;
use crate::error::ReadError;

/// The most PRs one search returns: GraphQL's page limit.
pub const MAX_PAGE_SIZE: usize = 100;

/// Extra PRs a full read asks for over the probe's count, for a PR opened between the two calls.
pub const PAGE_HEADROOM: usize = 5;

/// The reviews tab's page size for one owner's search.
pub const REVIEW_PAGE_SIZE: usize = 50;

/// The probe query: one GraphQL point.
pub const PROBE_QUERY: &str = "query($q:String!){search(query:$q,type:ISSUE,first:100){nodes{...on PullRequest{url updatedAt commits(last:1){nodes{commit{statusCheckRollup{state}}}}}}}}";

/// What one probe saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    /// Changes when a PR joins or leaves the list, is updated, or its CI rollup state moves.
    pub signature: String,
    /// PRs the search found.
    pub count: usize,
}

/// The page size for a full read of a list the probe counted `count` PRs in.
#[must_use]
pub fn page_size_for(count: usize) -> usize {
    MAX_PAGE_SIZE.min(1.max(count.saturating_add(PAGE_HEADROOM)))
}

/// The search string of the "my PRs" list.
#[must_use]
pub fn search_query(orgs: &[String]) -> String {
    let mut parts = vec![
        "is:pr".to_owned(),
        "is:open".to_owned(),
        "author:@me".to_owned(),
    ];
    parts.extend(orgs.iter().map(|org| format!("user:{org}")));
    parts.push("sort:updated-desc".to_owned());
    parts.join(" ")
}

/// The search string of the reviews list for one owner (none: every owner).
#[must_use]
pub fn review_search_string(login: &str, org: Option<&str>) -> String {
    let org = org.map_or_else(String::new, |owner| format!(" org:{owner}"));
    format!("is:pr is:open archived:false review-requested:{login}{org} sort:updated-desc")
}

fn first_error(reply: &Value) -> Option<&str> {
    reply.pointer("/errors/0/message").and_then(Value::as_str)
}

/// The probe from a reply. A reply with no `data.search.nodes` is a failure of the whole call.
///
/// # Errors
/// GitHub's first error message, else that the reply had no search results.
pub fn parse_probe(reply: &Value) -> Result<Probe, ReadError> {
    let Some(nodes) = reply
        .pointer("/data/search/nodes")
        .and_then(Value::as_array)
    else {
        return Err(first_error(reply).map_or(
            ReadError::Missing("GitHub reply had no search results"),
            |text| ReadError::Reported(text.to_owned()),
        ));
    };
    let mut lines: Vec<String> = nodes
        .iter()
        .filter(|node| node.is_object())
        .filter_map(|node| {
            let url = node.get("url").and_then(Value::as_str)?;
            let updated = node.get("updatedAt").and_then(Value::as_str).unwrap_or("");
            let rollup = node
                .pointer("/commits/nodes/0/commit/statusCheckRollup/state")
                .and_then(Value::as_str)
                .unwrap_or("");
            Some(format!("{url} {updated} {rollup}"))
        })
        .collect();
    lines.sort();
    Ok(Probe {
        count: lines.len(),
        signature: lines.join("\n"),
    })
}

/// One signature for several searches (the reviews tab runs one per owner), in the order they ran.
#[must_use]
pub fn combined_signature(probes: &[Probe]) -> String {
    probes
        .iter()
        .map(|parsed| parsed.signature.as_str())
        .collect::<Vec<_>>()
        .join("\n--\n")
}

/// Probe search string `q`. `forced` is the user's own refresh, which a rate-limit pause lets through once.
///
/// # Errors
/// The text of the failure: GitHub's, or the gate's pause.
pub async fn read_probe<Gql: GraphQl>(
    gql: &Gql,
    query: &str,
    forced: bool,
) -> Result<Probe, ReadError> {
    let reply = gql
        .query(PROBE_QUERY, &json!({ "q": query }), forced)
        .await?;
    parse_probe(&reply)
}
