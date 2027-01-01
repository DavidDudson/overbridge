use ob_prlist::Listed;
use serde_json::json;

use crate::prlist_rows::*;
use crate::prlist_status::Bad;
use pretty_assertions::assert_eq;

#[test]
fn the_clock_prints_as_to_iso_string_does() {
    assert_eq!(iso(0).as_deref(), Some("1970-01-01T00:00:00.000Z"));
    assert_eq!(
        iso(1_800_000_000_123).as_deref(),
        Some("2027-01-15T08:00:00.123Z")
    );
    assert_eq!(
        iso(951_782_400_000).as_deref(),
        Some("2000-02-29T00:00:00.000Z")
    );
}

#[test]
fn a_probe_signature_sorts_its_lines_and_counts_the_prs() {
    let reply = r#"{"data":{"search":{"nodes":[
        {"url":"u2","updatedAt":"t","mergeable":"CONFLICTING","commits":{"nodes":[{"commit":{"statusCheckRollup":{"state":"PENDING"}}}]}},
        {"url":"u1"},{"nope":1}]}}}"#;

    assert_eq!(
        parse_probe(reply),
        Ok(Probe {
            signature: "u1   \nu2 t PENDING CONFLICTING".to_owned(),
            count: 2,
            found: [("u2", "u2 t PENDING CONFLICTING"), ("u1", "u1   ")]
                .map(|(url, line)| Listed {
                    id: String::new(),
                    url: url.to_owned(),
                    line: line.to_owned(),
                })
                .to_vec(),
        })
    );
}

#[test]
fn a_reply_without_data_fails_with_githubs_first_error() {
    assert_eq!(
        search_from_graphql(r#"{"errors":[{"message":"Bad credentials"}]}"#),
        Err(Bad::Error("Bad credentials".to_owned()))
    );
    assert_eq!(
        rows_from_details(crate::testkit_bots::BOTS, "{}"),
        Err(Bad::Error("GitHub reply had no PRs".to_owned()))
    );
    assert_eq!(
        parse_probe("<html>"),
        Err(Bad::Error("GitHub reply was not JSON".to_owned()))
    );
}

#[test]
fn an_open_pr_is_a_row_in_the_order_typescript_writes_its_keys() {
    let reply = r#"{"data":{"nodes":[{"number":7,"url":"https://github.com/a/b/pull/7","title":"T\u0007","isDraft":false,
        "updatedAt":"2026-01-01T00:00:00Z","reviewDecision":null,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
        "headRefName":"feat","baseRefName":"main","isCrossRepository":false,"author":{"login":"me"},
        "repository":{"nameWithOwner":"a/b"},
        "commits":{"nodes":[{"commit":{"committedDate":"2026-01-01T00:00:00Z","statusCheckRollup":{"state":"PENDING","contexts":{"pageInfo":{"hasNextPage":false},"nodes":[{"__typename":"CheckRun","name":"build","status":"IN_PROGRESS","startedAt":"2026-01-01T00:01:00Z"}]}}}}]},
        "reviewThreads":{"nodes":[{"isResolved":false,"comments":{"nodes":[{"author":{"login":"bob","__typename":"User"}}]}}]},
        "latestReviews":{"nodes":[{"author":{"login":"coderabbitai","__typename":"Bot"},"state":"APPROVED","submittedAt":"2026-01-01T00:02:00Z","url":"r"}]}},
        null,{"title":"no url"}]}}"#;
    let rows = rows_from_details(crate::testkit_bots::BOTS, reply).unwrap();

    assert_eq!(
        serde_json::to_string(&rows).unwrap(),
        r#"[{"repo":"a/b","number":7,"title":"T","url":"https://github.com/a/b/pull/7","author":"me","draft":false,"updatedAt":"2026-01-01T00:00:00Z","ci":"pending","decision":"","bots":[{"name":"Copilot","state":"none","url":"https://github.com/a/b/pull/7"},{"name":"CodeRabbit","state":"reviewed","url":"r"}],"mergeState":"CLEAN","pending":["build"],"jobs":{"done":0,"total":1,"running":1},"checkJobs":[{"name":"build","state":"running","startedAt":1767225660000}],"humanThreads":1,"branch":"feat","base":"main","mergeable":"MERGEABLE","headPushedAt":"2026-01-01T00:01:00Z","activity":{"coderabbitai":"2026-01-01T00:02:00Z"}}]"#
    );
}

#[test]
fn a_number_javascript_would_print_differently_is_left_to_typescript() {
    let reply = r#"{"data":{"nodes":[{"number":7.5,"url":"u"}]}}"#;

    assert_eq!(
        rows_from_details(crate::testkit_bots::BOTS, reply),
        Err(Bad::Unsupported)
    );
}

#[test]
fn merged_rows_keep_only_merged_prs_and_the_merge_time() {
    let reply = r#"{"data":{"search":{"nodes":[{"id":"A"},{"x":1},{"id":"B"}]},"recent":{"nodes":[
        {"number":3,"url":"u3","title":"t","state":"MERGED","updatedAt":"u","mergedAt":"m","author":{"login":"me"},"repository":{"nameWithOwner":"a/b"}},
        {"number":4,"url":"u4","state":"CLOSED"}]}}}"#;
    let found = search_from_graphql(reply).unwrap();

    assert_eq!(found.ids, vec!["A", "B"]);
    assert_eq!(
        serde_json::to_string(&found.merged).unwrap(),
        r#"[{"repo":"a/b","number":3,"title":"t","url":"u3","author":"me","draft":false,"updatedAt":"m","merged":true}]"#
    );
}

#[test]
fn review_rows_are_deduplicated_by_url_and_ordered_newest_first() {
    let row = |url: &str, at: &str| json!({"url": url, "updatedAt": at});
    let merged = merge_rows(vec![
        vec![
            row("a", "2026-01-01T00:00:00Z"),
            row("b", "2026-01-03T00:00:00Z"),
        ],
        vec![row("a", "2026-01-02T00:00:00Z")],
    ])
    .unwrap();

    assert_eq!(
        merged,
        vec![
            row("b", "2026-01-03T00:00:00Z"),
            row("a", "2026-01-02T00:00:00Z")
        ]
    );
    assert_eq!(
        merge_rows(vec![vec![row("a", "later")]]),
        Err(Bad::Unsupported)
    );
}

#[test]
fn a_team_review_names_the_team_and_a_direct_one_does_not() {
    let reply = r#"{"data":{"nodes":[
      {"number":1,"title":"t","url":"u","isDraft":false,"updatedAt":"2026-01-01T00:00:00Z","repository":{"nameWithOwner":"a/b"},"author":null,
       "reviewRequests":{"nodes":[{"requestedReviewer":{"__typename":"Team","slug":"core","organization":{"login":"Acme"}}}]},
       "reviewThreads":{"nodes":[
         {"isResolved":false,"comments":{"nodes":[{"author":{"login":"bob","__typename":"User"}}]}},
         {"isResolved":false,"comments":{"nodes":[{"author":{"login":"ci","__typename":"Bot"}}]}},
         {"isResolved":true,"comments":{"nodes":[{"author":{"login":"sue","__typename":"User"}}]}}]},"commits":{"nodes":[]}},
      {"number":2,"title":"t","url":"v","isDraft":true,"updatedAt":"2026-01-01T00:00:00Z","repository":{"nameWithOwner":"a/b"},
       "reviewRequests":{"nodes":[{"requestedReviewer":{"__typename":"User","login":"Me"}}]},"commits":null},
      {"__typename":"Issue"},null]}}"#;
    let rows = rows_from_reviews(crate::testkit_bots::BOTS, reply, "me").unwrap();
    assert_eq!(rows[0]["humanThreads"], json!(1));
    assert_eq!(rows[0]["botThreads"], json!(1));

    let groups: Vec<_> = rows
        .iter()
        .map(|result| (result["group"].clone(), result.get("via").cloned()))
        .collect();

    assert_eq!(
        groups,
        vec![
            (json!("team"), Some(json!("Acme/core"))),
            (json!("direct"), None)
        ]
    );
}

#[test]
fn a_reply_of_the_wrong_shape_is_a_failed_read_with_a_note() {
    let odd = r#"{"data":{"nodes":[{"number":1,"repository":{"nameWithOwner":"a/b"}}]}}"#;
    let wrong_type = r#"{"data":{"nodes":"x"}}"#;

    assert_eq!(
        rows_from_reviews(crate::testkit_bots::BOTS, odd, "me"),
        Err(Bad::Error("unexpected reply shape".to_owned()))
    );
    assert_eq!(
        rows_from_reviews(crate::testkit_bots::BOTS, wrong_type, "me"),
        Err(Bad::Error("GitHub reply had no PRs".to_owned()))
    );
}
