//! The PR list's full read: one search for open PR ids and recent merges, then details `PRS_PER_CALL` PRs at a
//! time, `PARALLEL_CALLS` calls at once, in search order.
//!
//! Reviews: `review_rows.rs`. Both use [`GraphQl`], so tests inject the transport.

use std::collections::{HashMap, HashSet};
use std::future::poll_fn;
use std::pin::Pin;
use std::task::Poll;

use ob_prlist::{Listed, split_reuse};
use serde_json::{Value, json};

use crate::GhError;
use crate::bulk::GraphQl;
use crate::failure::GhFailure;
use crate::gates::carry_seen_at;
use crate::prlist::FullRead;
use crate::probe::{MAX_PAGE_SIZE, search_query};
use crate::query::str_of;
use crate::reply_error::ReplyError;
use crate::review_rows::{ReviewRead, read_reviews};
use crate::rows::{merged_row_of, open_row_of};
use ob_forge::PrListKind;
use ob_prlist::Bots;
use ob_time::{date_text, iso_text};

/// PRs per detail call: GitHub takes about a second per PR to resolve the fragment, and its gateway gives up (502/504) near 10 s.
pub(crate) const PRS_PER_CALL: usize = 4;

/// Detail calls in flight at once.
pub(crate) const PARALLEL_CALLS: usize = 4;

/// How many recently merged PRs the list's last section reads.
pub(crate) const MERGED_PAGE_SIZE: usize = 10;

/// How far back the merged section looks.
pub const MERGED_WINDOW_MS: u64 = 24 * 3_600_000;

/// The fields of a PR the batched read asks for, shared with the workspace cards.
pub const PR_FRAGMENT: &str = r"fragment F on PullRequest{url title isDraft createdAt mergedAt updatedAt state headRefOid headRefName baseRefName isCrossRepository mergeable mergeStateStatus reviewDecision author{login}
labels(first:20){nodes{name} pageInfo{hasNextPage}}
reviewRequests(first:20){pageInfo{hasNextPage} nodes{requestedReviewer{__typename ...on User{login} ...on Bot{login} ...on Team{name}}}}
latestReviews(first:20){pageInfo{hasNextPage} nodes{author{__typename login} state submittedAt url}}
comments(last:100){pageInfo{hasPreviousPage} nodes{author{__typename login} body createdAt url}}
reviewThreads(first:100){pageInfo{hasNextPage} nodes{isResolved comments(first:1){nodes{author{__typename login}}}}}
commits(last:1){nodes{commit{committedDate statusCheckRollup{contexts(first:100){pageInfo{hasNextPage} nodes{__typename ...on CheckRun{name checkSuite{workflowRun{workflow{name}}} status conclusion detailsUrl startedAt completedAt} ...on StatusContext{context state targetUrl}}}}}}}}";

/// The search for up to `page_size` open PRs' ids, plus the recent merges. It asks for no PR details, so it stays fast at any size.
#[must_use]
pub fn search_graphql(page_size: usize) -> String {
    format!(
        "query($q:String!,$m:String!){{rateLimit{{cost remaining resetAt}} search(query:$q,type:ISSUE,first:{page_size}){{nodes{{...on PullRequest{{id}}}}}} recent:search(query:$m,type:ISSUE,first:{MERGED_PAGE_SIZE}){{nodes{{...on PullRequest{{number url title state updatedAt mergedAt author{{login}} repository{{nameWithOwner}}}}}}}}}}"
    )
}

/// The details of the PRs with `$ids`, in the shape a row reads.
#[must_use]
pub fn detail_graphql() -> String {
    format!(
        "query($ids:[ID!]!){{rateLimit{{cost remaining resetAt}} nodes(ids:$ids){{...on PullRequest{{...F baseRef{{associatedPullRequests(first:1,orderBy:{{field:CREATED_AT,direction:DESC}}){{nodes{{number state baseRefName headRefOid}}}} target{{oid}} branchProtectionRule{{id}} rules{{totalCount}}}} number author{{login}} reviewDecision isInMergeQueue autoMergeRequest{{enabledAt}} repository{{nameWithOwner defaultBranchRef{{name}}}} commits(last:1){{nodes{{commit{{statusCheckRollup{{state}}}}}}}}}}}}}} {PR_FRAGMENT}"
    )
}

/// The search for what I merged since `now - MERGED_WINDOW_MS` (GitHub takes a date, so it can include a few hours more).
#[must_use]
pub fn merged_query(orgs: &[String], now: u64) -> String {
    let mut parts = vec![
        "is:pr".to_owned(),
        "is:merged".to_owned(),
        "author:@me".to_owned(),
        format!(
            "merged:>={}",
            date_text(now.saturating_sub(MERGED_WINDOW_MS))
        ),
    ];
    parts.extend(orgs.iter().map(|org| format!("user:{org}")));
    parts.push("sort:updated-desc".to_owned());
    parts.join(" ")
}

/// What the search read: the open PRs' ids, in search order, and the recent merges as rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    /// Open PR ids.
    pub ids: Vec<String>,
    /// Recently merged PRs.
    pub merged: Vec<Value>,
}

/// The open PRs' ids and recent merges' rows. A reply with no `data.search.nodes` fails the whole call.
///
/// # Errors
/// GitHub's first error message, else that the reply had no search results.
pub(crate) fn search_from_reply(reply: &Value) -> Result<Search, ReplyError> {
    let Some(nodes) = reply
        .pointer("/data/search/nodes")
        .and_then(Value::as_array)
    else {
        return Err(ReplyError::first_or(reply, ReplyError::NoSearch));
    };
    let ids = nodes
        .iter()
        .filter(|node| node.is_object())
        .filter_map(|number| str_of(number, "id").map(str::to_owned))
        .collect();
    let merged = reply
        .pointer("/data/recent/nodes")
        .and_then(Value::as_array)
        .map_or_default(|recent| {
            recent
                .iter()
                .filter(|node| node.is_object())
                .filter_map(merged_row_of)
                .collect()
        });
    Ok(Search { ids, merged })
}

/// Rows from a detail reply. A reply with no `data.nodes` fails the whole call.
///
/// # Errors
/// GitHub's first error message, else that the reply had no pull requests.
pub(crate) fn rows_from_details(bots: Bots, reply: &Value) -> Result<Vec<Value>, ReplyError> {
    let Some(nodes) = reply.pointer("/data/nodes").and_then(Value::as_array) else {
        return Err(ReplyError::first_or(reply, ReplyError::NoPullRequests));
    };
    Ok(nodes
        .iter()
        .filter(|node| node.is_object())
        .filter_map(|node| open_row_of(bots, node))
        .collect())
}

/// The rows of the PRs with `ids`. GitHub answers a busy moment with a 502 or 504, so a failed call is tried once more,
/// but never one a rate limit stopped.
async fn detail_rows<Gql: GraphQl>(
    bots: Bots,
    gql: &Gql,
    ids: &[String],
    forced: bool,
) -> Result<Vec<Value>, GhFailure> {
    let query = detail_graphql();
    let once = || async {
        let reply = gql
            .query(&query, &json!({ "ids": ids }), forced)
            .await
            .map_err(|err| {
                // a paused gate sends nothing, so only a sent request that met the limit matters
                let limited = matches!(err, GhError::RateLimited(_));
                let failure = GhFailure::Query {
                    step: " (details)",
                    source: err,
                };
                (limited, failure)
            })?;
        rows_from_details(bots, &reply).map_err(|err| (false, GhFailure::from(err)))
    };
    match once().await {
        Ok(rows) => Ok(rows),
        Err((true, why)) => Err(why),
        Err(_) => once().await.map_err(|(_, why)| why),
    }
}

/// Every future's output, in order, polled together. A wave of detail calls waits here, so no more than `PARALLEL_CALLS` run at once.
async fn join_all<Output, F: Future<Output = Output>>(futures: Vec<F>) -> Vec<Output> {
    let mut slots: Vec<(Pin<Box<F>>, Option<Output>)> = futures
        .into_iter()
        .map(|field| (Box::pin(field), None))
        .collect();
    poll_fn(|cx| {
        let mut done = true;
        for (future, out) in &mut slots {
            if out.is_none() {
                match future.as_mut().poll(cx) {
                    Poll::Ready(value) => *out = Some(value),
                    Poll::Pending => done = false,
                }
            }
        }
        if done { Poll::Ready(()) } else { Poll::Pending }
    })
    .await;
    slots.into_iter().filter_map(|(_, out)| out).collect()
}

/// Read up to `page_size` PRs: a search for ids, details `PRS_PER_CALL` at a time, `PARALLEL_CALLS` calls at once, in search order,
/// then recent merges. `now` is the clock for the merged window.
///
/// # Errors
/// The failure of the search, or of a detail call twice.
pub async fn read_my_prs<Gql: GraphQl>(
    (bots, gql): (Bots, &Gql),
    orgs: &[String],
    page_size: usize,
    now: u64,
    forced: bool,
) -> Result<Vec<Value>, GhFailure> {
    let read = MyRead {
        bots,
        orgs,
        page_size,
        now,
        forced,
    };
    read_moved_prs(gql, read, &[], Vec::new()).await
}

/// What one read of your PRs asks.
#[derive(Clone, Copy)]
struct MyRead<'a> {
    bots: Bots,
    orgs: &'a [String],
    page_size: usize,
    now: u64,
    forced: bool,
}

/// The held rows that still stand: all but a PR stacked on one that left the list, whose parent may have merged.
fn still_stacked(kept: Vec<Value>, old: &[Value], listed: &[Listed]) -> Vec<Value> {
    let open: HashSet<&str> = listed.iter().map(|pull| pull.url.as_str()).collect();
    let gone: HashSet<(&str, &str)> = old
        .iter()
        .filter(|row| !open.contains(text_of(row, "url")))
        .map(|row| (text_of(row, "repo"), text_of(row, "branch")))
        .collect();

    kept.into_iter()
        .filter(|row| !gone.contains(&(text_of(row, "repo"), text_of(row, "base"))))
        .collect()
}

fn text_of<'row>(row: &'row Value, key: &str) -> &'row str {
    row.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `read_my_prs`, reading details only for the PRs not among `kept`, which stand in for theirs.
async fn read_moved_prs<Gql: GraphQl>(
    gql: &Gql,
    read: MyRead<'_>,
    listed: &[Listed],
    kept: Vec<Value>,
) -> Result<Vec<Value>, GhFailure> {
    let MyRead {
        bots,
        orgs,
        page_size,
        now,
        forced,
    } = read;
    let vars = json!({ "q": search_query(orgs), "m": merged_query(orgs, now) });
    let reply = gql
        .query(&search_graphql(page_size), &vars, forced)
        .await
        .map_err(|source| GhFailure::Query {
            step: " (search)",
            source,
        })?;
    let Search { ids, merged } = search_from_reply(&reply)?;
    // a PR that merged since the probe is no longer found: its held row goes with it
    let found: HashSet<&str> = listed
        .iter()
        .filter(|pull| ids.contains(&pull.id))
        .map(|pull| pull.url.as_str())
        .collect();
    let kept: Vec<Value> = kept
        .into_iter()
        .filter(|row| found.contains(text_of(row, "url")))
        .collect();
    let held: HashSet<&str> = kept.iter().map(|row| text_of(row, "url")).collect();
    let stands: HashSet<&str> = listed
        .iter()
        .filter(|pull| held.contains(pull.url.as_str()))
        .map(|pull| pull.id.as_str())
        .collect();
    let moved: Vec<String> = ids
        .into_iter()
        .filter(|id| !stands.contains(id.as_str()))
        .collect();
    let calls: Vec<&[String]> = moved.chunks(PRS_PER_CALL).collect();
    let mut rows = Vec::new();
    for wave in calls.chunks(PARALLEL_CALLS) {
        let replies = join_all(
            wave.iter()
                .map(|part| detail_rows(bots, gql, part, forced))
                .collect(),
        )
        .await;
        for part in replies {
            rows.extend(part?);
        }
    }
    rows.extend(kept);
    // the search's order; one the probe did not list is newer than the probe
    let order: HashMap<&str, usize> = listed
        .iter()
        .enumerate()
        .map(|(at, pull)| (pull.url.as_str(), at))
        .collect();
    rows.sort_by_key(|row| order.get(text_of(row, "url")).copied().unwrap_or(0));
    rows.extend(merged);
    Ok(rows)
}

/// `PrListDeps::read_full`'s read: the `req.kind` rows, first sightings carried over from `req.old_rows`; `gate_rows` applies CI gates.
///
/// # Errors
/// A failed search or detail read; the reviews list also fails with no login.
pub async fn read_full_rows<Gql: GraphQl>(
    bots: Bots,
    gql: &Gql,
    req: &FullRead<'_>,
) -> Result<Vec<Value>, GhFailure> {
    let rows = match req.kind {
        PrListKind::Prs => {
            let size = req.page_sizes.first().copied().unwrap_or(MAX_PAGE_SIZE);
            let reuse = split_reuse(req.listed, req.signature, req.old_rows);
            let kept = still_stacked(reuse.kept, req.old_rows, req.listed);
            let read = MyRead {
                bots,
                orgs: req.orgs,
                page_size: size,
                now: req.now,
                forced: req.forced,
            };
            read_moved_prs(gql, read, req.listed, kept).await?
        }
        PrListKind::Reviews => {
            let login = req
                .login
                .ok_or_else(|| GhFailure::Usage("the reviews list needs your login".into()))?;
            let reuse = split_reuse(req.listed, req.signature, req.old_rows);
            let ask = ReviewRead {
                orgs: req.orgs,
                page_sizes: req.page_sizes,
                login,
                forced: req.forced,
            };
            read_reviews(bots, gql, ask, reuse).await?
        }
    };
    Ok(carry_seen_at(&rows, req.old_rows, &iso_text(req.now)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    struct Limited(std::sync::atomic::AtomicUsize);

    impl GraphQl for Limited {
        fn query(
            &self,
            _: &str,
            _: &Value,
            _: bool,
        ) -> impl Future<Output = Result<Value, GhError>> + Send {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::future::ready(Err(GhError::RateLimited("slow down".to_owned())))
        }
    }

    #[tokio::test]
    async fn a_rate_limited_detail_read_is_not_retried() {
        let gql = Limited(std::sync::atomic::AtomicUsize::new(0));

        let read = detail_rows(crate::testkit_bots::BOTS, &gql, &["id".to_owned()], false).await;

        let Err(failure) = read else {
            panic!("{read:?}");
        };
        assert_eq!(
            failure.to_string(),
            "gh api graphql failed: slow down (details)"
        );
        assert!(
            matches!(
                failure,
                GhFailure::Query {
                    source: GhError::RateLimited(_),
                    ..
                }
            ),
            "{failure:?}"
        );
        assert_eq!(gql.0.into_inner(), 1);
    }

    #[test]
    fn a_reply_with_no_data_fails_with_githubs_message_or_what_was_missing() {
        let bad = json!({ "errors": [{ "message": "Bad credentials" }] });
        let empty = json!({});
        let github = || ReplyError::GitHub("Bad credentials".to_owned());

        assert_eq!(search_from_reply(&bad).map(|_| ()), Err(github()));
        assert_eq!(
            search_from_reply(&empty).map(|_| ()),
            Err(ReplyError::NoSearch)
        );
        assert_eq!(
            rows_from_details(crate::testkit_bots::BOTS, &bad),
            Err(github())
        );
        assert_eq!(
            rows_from_details(crate::testkit_bots::BOTS, &empty),
            Err(ReplyError::NoPullRequests)
        );
    }
}
