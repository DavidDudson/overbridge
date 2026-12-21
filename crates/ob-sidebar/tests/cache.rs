//! The card label, item id and cache age against the TypeScript (`tests/golden/cache.json`, frozen: the TypeScript that recorded it is gone).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        Headline, STALE_CACHE_MS, Section, cache_is_stale, card_id, card_label, fault_entry,
    };
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/cache.json")).expect("golden json")
    }

    #[test]
    fn labels_and_ids_match() {
        for case in golden()["labels"].as_array().expect("labels") {
            let cache: Headline = serde_json::from_value(case["cache"].clone()).expect("cache");
            let ws = case["ws"].as_str().expect("ws");

            assert_eq!(
                Value::from(card_label(ws, &cache)),
                case["label"],
                "label of {case}"
            );
            assert_eq!(
                card_id(&cache).map_or(Value::Null, Value::from),
                case["id"],
                "id of {case}"
            );
        }
    }

    #[test]
    fn staleness_matches() {
        let golden = golden();

        assert_eq!(golden["staleMs"].as_f64(), Some(STALE_CACHE_MS));

        for case in golden["stale"].as_array().expect("stale") {
            assert_eq!(
                Value::from(cache_is_stale(case["at"].as_f64(), 1_800_000_000_000.0)),
                case["out"],
                "stale of {case}"
            );
        }
    }

    #[test]
    fn a_fault_card_has_a_label_and_no_state() {
        let card = fault_entry("w1", Section::Workspaces, "bad record", None);

        assert_eq!(
            (
                card.label.as_str(),
                card.fault.as_deref(),
                card.glyph.as_str(),
                card.state
            ),
            ("w1", Some("bad record"), "\u{b7}", None)
        );
    }
}
