//! The one-point PR list probe: each listed PR's URL, update time and CI state from the full read's searches,
//! so a refresh skips the full read while the list is unchanged.

use serde_json::{Value, json};

use ob_prlist::Listed;

use crate::bulk::GraphQl;
use crate::reply_error::ReplyError;

/// The most PRs one search returns: GraphQL's page limit.
pub const MAX_PAGE_SIZE: usize = 100;

/// Extra PRs a full read asks for over the probe's count, for a PR opened between the two calls.
pub(crate) const PAGE_HEADROOM: usize = 5;

/// The reviews tab's page size for one owner's search.
pub const REVIEW_PAGE_SIZE: usize = 50;

/// The probe query: one GraphQL point.
pub const PROBE_QUERY: &str = "query($q:String!){rateLimit{cost remaining resetAt} search(query:$q,type:ISSUE,first:100){nodes{...on PullRequest{id url updatedAt mergeable commits(last:1){nodes{commit{statusCheckRollup{state}}}}}}}}";

/// What one probe saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    /// Changes when a PR joins or leaves the list, is updated, or its CI rollup state moves.
    pub signature: String,
    /// PRs the search found.
    pub count: usize,
    /// The PRs found, in search order.
    pub found: Vec<Listed>,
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

pub(crate) fn dropped_search_string(login: &str, org: Option<&str>) -> String {
    let org = org.map_or_else(String::new, |owner| format!(" org:{owner}"));
    format!(
        "is:pr is:open archived:false reviewed-by:{login} -review-requested:{login} -author:{login}{org} sort:updated-desc"
    )
}

/// The probe from a reply.
///
/// # Errors
/// A reply with no `data.search.nodes` fails the whole call: GitHub's first error message, else no search
/// results.
pub fn parse_probe(reply: &Value) -> Result<Probe, ReplyError> {
    let Some(nodes) = reply
        .pointer("/data/search/nodes")
        .and_then(Value::as_array)
    else {
        return Err(ReplyError::first_or(reply, ReplyError::NoSearch));
    };
    let found: Vec<Listed> = nodes
        .iter()
        .filter(|node| node.is_object())
        .filter_map(|node| {
            let url = node.get("url").and_then(Value::as_str)?;
            let updated = node.get("updatedAt").and_then(Value::as_str).unwrap_or("");
            // a base that moves turns a PR conflicting with no new update time
            let mergeable = node.get("mergeable").and_then(Value::as_str).unwrap_or("");
            let rollup = node
                .pointer("/commits/nodes/0/commit/statusCheckRollup/state")
                .and_then(Value::as_str)
                .unwrap_or("");
            Some(Listed {
                id: node
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                url: url.to_owned(),
                line: format!("{url} {updated} {rollup} {mergeable}"),
            })
        })
        .collect();
    let mut lines: Vec<&str> = found.iter().map(|pull| pull.line.as_str()).collect();
    lines.sort_unstable();
    Ok(Probe {
        count: lines.len(),
        signature: lines.join("\n"),
        found,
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

/// Probe search string `q`. `forced` (the user's refresh) passes a rate-limit pause once.
///
/// # Errors
/// The text of the failure: GitHub's, or the gate's pause.
pub async fn read_probe<Gql: GraphQl>(
    gql: &Gql,
    query: &str,
    forced: bool,
) -> Result<Probe, String> {
    let reply = gql
        .query(PROBE_QUERY, &json!({ "q": query }), forced)
        .await
        .map_err(|err| err.to_string())?;
    parse_probe(&reply).map_err(|err| err.to_string())
}
