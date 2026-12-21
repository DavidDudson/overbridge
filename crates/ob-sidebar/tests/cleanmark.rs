//! The cleanup mark and local review against the TypeScript (`tests/golden/cleanmark.json`, frozen: the TypeScript that recorded it is gone).

#[cfg(test)]
mod cases {
    use std::collections::{BTreeMap, HashMap};

    use ob_sidebar::{
        HeadTarget, MarkRepo, head_target, mark_live, mark_text, parse_local_review, ref_sha,
    };
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/cleanmark.json")).expect("golden json")
    }

    #[test]
    fn head_shas_match() {
        for case in golden()["heads"].as_array().expect("heads") {
            let found = match head_target(case["head"].as_str().expect("head")) {
                Some(HeadTarget::Sha(sha)) => Some(sha),
                Some(HeadTarget::Ref(name)) => {
                    ref_sha(&name, case["loose"].as_str(), case["packed"].as_str())
                }
                None => None,
            };

            assert_eq!(found.as_deref(), case["sha"].as_str(), "head of {case}");
        }
    }

    #[test]
    fn marks_are_live_as_the_typescript_says() {
        for case in golden()["live"].as_array().expect("live") {
            let heads: BTreeMap<String, String> =
                case["heads"].as_object().map_or_else(BTreeMap::new, |map| {
                    map.iter()
                        .map(|(repo, sha)| (repo.clone(), sha.as_str().expect("sha").to_owned()))
                        .collect()
                });
            let repos: HashMap<String, MarkRepo> = case["repos"]
                .as_object()
                .expect("repos")
                .iter()
                .map(|(repo, found)| {
                    (
                        repo.clone(),
                        MarkRepo {
                            sha: found["sha"].as_str().map(str::to_owned),
                            pr: found["pr"].as_bool().expect("pr"),
                        },
                    )
                })
                .collect();
            let mark = !case["heads"].is_null();

            assert_eq!(
                mark && mark_live(&heads, &repos),
                case["live"].as_bool().expect("live"),
                "live of {case}"
            );
        }
    }

    #[test]
    fn mark_text_and_reviews_match() {
        let golden = golden();

        for case in golden["text"].as_array().expect("text") {
            let items: Vec<String> = case["items"]
                .as_array()
                .expect("items")
                .iter()
                .map(|item| item.as_str().expect("item").to_owned())
                .collect();

            assert_eq!(
                mark_text(case["reason"].as_str().expect("reason"), &items),
                case["text"].as_str().expect("text"),
                "text of {case}"
            );
        }

        for case in golden["reviews"].as_array().expect("reviews") {
            let found = parse_local_review(&case["raw"]);

            assert_eq!(
                found.map(|review| (review.at, review.findings, review.fixed)),
                case["review"].as_object().map(|map| (
                    map["at"].as_f64().expect("at"),
                    map["findings"].as_f64().expect("findings"),
                    map.get("fixed").and_then(Value::as_f64)
                )),
                "review of {case}"
            );
        }
    }
}
