//! The help groups against what the TypeScript listed for each pane (`tests/golden/help_keys.json`, made by `tests/golden/record-help-keys.ts`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{BoundKeys, HelpEntry, HelpGroup, HelpOptions, help_groups};
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    fn titles(groups: &[HelpGroup]) -> Vec<&str> {
        groups.iter().map(|group| group.title.as_str()).collect()
    }

    #[test]
    fn each_pane_lists_its_keys_as_the_ts_did() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/help_keys.json")).expect("golden json");

        for case in golden["cases"].as_array().expect("cases") {
            let fault = case["fault"].as_str();
            let options = HelpOptions {
                group_key: case["groupKey"].as_bool().expect("groupKey"),
                fault,
            };
            let want: Vec<HelpGroup> =
                serde_json::from_value(case["groups"].clone()).expect("groups");

            assert_eq!(
                help_groups(case["pane"].as_str(), &BoundKeys::default(), options),
                want,
                "case {case}"
            );
        }
    }

    #[test]
    fn bound_keys_follow_their_pane_and_the_sidebar_gets_a_group() {
        let bound = BoundKeys {
            panes: [(
                "prs".to_owned(),
                vec![HelpEntry {
                    key: "Z".to_owned(),
                    word: "zap".to_owned(),
                }],
            )]
            .into(),
            sidebar: vec![HelpEntry {
                key: "Q".to_owned(),
                word: "quux".to_owned(),
            }],
        };
        let groups = help_groups(None, &bound, HelpOptions::default());
        let prs = groups
            .iter()
            .find(|group| group.title == "Pull Requests")
            .expect("prs group");

        assert_eq!(
            prs.entries.last().map(|entry| entry.word.as_str()),
            Some("zap")
        );
        assert_eq!(titles(&groups).get(4), Some(&"Bindings"));
    }
}
