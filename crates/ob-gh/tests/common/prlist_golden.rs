//! Golden replay of the PR list probes, notification verdicts, mentions and query text.

use std::collections::BTreeSet;

use ob_gh::{
    NotifAnswer, NotifState, NotifVerdict, PROBE_QUERY, Probe, RestReply, combined_signature,
    is_github_item, judge_notifs, mention_query, mentions_user, page_size_for, parse_mention_reply,
    parse_probe, review_search_string, search_query, watched_keys,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn fixtures() -> Value {
    serde_json::from_str(include_str!("../fixtures/prlist.json")).unwrap()
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn probes_read_as_the_typescript_ones_do() {
    for case in fixtures()["probes"].as_array().unwrap() {
        let got = match parse_probe(&parsed(case["reply"].as_str().unwrap())) {
            Ok(parsed) => json!({ "ok": { "signature": parsed.signature, "count": parsed.count } }),
            Err(err) => json!({ "error": err }),
        };
        assert_eq!(got, case["expected"], "{}", case["name"]);
    }
}

fn state_json(notif_state: &NotifState) -> Value {
    let mut owner = json!({ "nextAt": notif_state.next_at, "retryAt": notif_state.retry_at, "realAt": notif_state.real_at, "seen": notif_state.seen });
    if let Some(err) = &notif_state.etag {
        owner["etag"] = json!(err);
    }
    if let Some(last_modified) = &notif_state.last_modified {
        owner["lastModified"] = json!(last_modified);
    }
    owner
}

fn state_of(value: &Value) -> NotifState {
    NotifState {
        etag: value["etag"].as_str().map(str::to_owned),
        last_modified: value["lastModified"].as_str().map(str::to_owned),
        next_at: value["nextAt"].as_u64().unwrap(),
        retry_at: value["retryAt"].as_u64().unwrap(),
        real_at: value["realAt"].as_u64().unwrap(),
        seen: value["seen"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.as_str().unwrap().to_owned()))
            .collect(),
    }
}

#[test]
fn notification_replies_are_judged_as_the_typescript_code_does() {
    for case in fixtures()["verdicts"].as_array().unwrap() {
        let reply_json = &case["reply"];
        let reply = RestReply {
            status: u16::try_from(reply_json["status"].as_u64().unwrap()).unwrap(),
            headers: reply_json["headers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|head| {
                    (
                        head[0].as_str().unwrap().to_lowercase(),
                        head[1].as_str().unwrap().to_owned(),
                    )
                })
                .collect(),
            body: reply_json["body"].as_str().unwrap().to_owned(),
        };
        let watched: BTreeSet<String> = case["watched"]
            .as_array()
            .unwrap()
            .iter()
            .map(|word| word.as_str().unwrap().to_owned())
            .collect();
        let got = match judge_notifs(
            &reply,
            &state_of(&case["state"]),
            &watched,
            case["now"].as_u64().unwrap(),
        ) {
            NotifVerdict::Answer(NotifAnswer::Unchanged(signature)) => {
                json!({ "kind": "unchanged", "state": state_json(&signature) })
            }
            NotifVerdict::Answer(NotifAnswer::Changed { state, prs }) => {
                json!({ "kind": "changed", "state": state_json(&state), "prs": prs })
            }
            NotifVerdict::Unusable(reason) => json!({ "kind": "unusable", "reason": reason }),
        };
        assert_eq!(got, case["expected"], "{}", case["name"]);
    }
}

#[test]
fn watched_pr_urls_read_as_the_typescript_ones_do() {
    let fixture_set = fixtures();
    let urls: Vec<&str> = fixture_set["watched"]["urls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|url| url.as_str().unwrap())
        .collect();
    let mut want: Vec<String> = fixture_set["watched"]["expected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| key.as_str().unwrap().to_owned())
        .collect();
    want.sort();
    assert_eq!(watched_keys(urls).into_iter().collect::<Vec<_>>(), want);
}

#[test]
fn mentions_are_found_as_the_typescript_code_finds_them() {
    let fixture_set = fixtures();
    for case in fixture_set["mentions"].as_array().unwrap() {
        let got = mentions_user(
            case["body"].as_str().unwrap(),
            case["login"].as_str().unwrap(),
        );
        assert_eq!(got, case["expected"].as_bool().unwrap(), "{}", case["name"]);
    }
    for case in fixture_set["mentionReplies"].as_array().unwrap() {
        let urls: Vec<String> = case["urls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|url| url.as_str().unwrap().to_owned())
            .collect();
        let got = match parse_mention_reply(
            &parsed(case["reply"].as_str().unwrap()),
            &urls,
            case["me"].as_str().unwrap(),
        ) {
            Ok(mentions) => {
                json!({ "ok": mentions.into_iter().map(|(url, at)| json!([url, at])).collect::<Vec<_>>() })
            }
            Err(err) => json!({ "error": err }),
        };
        assert_eq!(got, case["expected"], "{}", case["name"]);
    }
    for case in fixture_set["github"].as_array().unwrap() {
        assert_eq!(
            is_github_item(case["url"].as_str().unwrap()),
            case["expected"].as_bool().unwrap(),
            "{}",
            case["url"]
        );
    }
}

#[test]
fn queries_and_searches_are_the_typescript_text() {
    let text = &fixtures()["text"];
    assert_eq!(PROBE_QUERY, text["probeQuery"].as_str().unwrap());
    text_cases_match(text);
    let probes = [
        Probe {
            signature: "a".into(),
            count: 1,
        },
        Probe {
            signature: "b\nc".into(),
            count: 2,
        },
    ];
    assert_eq!(
        combined_signature(&probes),
        text["combined"].as_str().unwrap()
    );
}

fn text_cases_match(text: &Value) {
    for case in text["mentionQuery"].as_array().unwrap() {
        assert_eq!(
            mention_query(usize::try_from(case["count"].as_u64().unwrap()).unwrap()),
            case["expected"].as_str().unwrap()
        );
    }
    for case in text["searchQuery"].as_array().unwrap() {
        let orgs: Vec<String> = serde_json::from_value(case["orgs"].clone()).unwrap();
        assert_eq!(search_query(&orgs), case["expected"].as_str().unwrap());
    }
    for case in text["searchString"].as_array().unwrap() {
        assert_eq!(
            review_search_string(case["login"].as_str().unwrap(), case["org"].as_str()),
            case["expected"].as_str().unwrap()
        );
    }
    for case in text["pageSizes"].as_array().unwrap() {
        assert_eq!(
            page_size_for(usize::try_from(case["count"].as_u64().unwrap()).unwrap()),
            usize::try_from(case["expected"].as_u64().unwrap()).unwrap()
        );
    }
}
