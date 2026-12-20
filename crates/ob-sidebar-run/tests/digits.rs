//! The numbers the sidebar publishes for the `@prs` panel.

#[cfg(test)]
mod cases {
    use std::fs;

    use ob_sidebar::{Entry, Section};
    use ob_sidebar_run::{Digits, digits_json};
    use pretty_assertions::assert_eq;

    fn card(tab: &str, section: Section) -> Entry {
        Entry {
            tab: tab.to_owned(),
            section,
            ..Entry::default()
        }
    }

    fn list() -> Vec<Entry> {
        vec![
            card("@root", Section::Orchestration),
            card("b", Section::Workspaces),
            card("a", Section::Watching),
        ]
    }

    #[test]
    fn workspaces_count_in_list_order_and_orchestration_tabs_have_none() {
        assert_eq!(digits_json(&list()), r#"{"b":1,"a":2}"#);
        assert_eq!(digits_json(&[]), "{}");
    }

    #[test]
    fn a_name_is_escaped_as_json() {
        let tab = card("q\"x", Section::Workspaces);

        assert_eq!(digits_json(&[tab]), r#"{"q\"x":1}"#);
    }

    #[test]
    fn publishing_replaces_the_file_when_the_order_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("sidebar-digits.json");
        let digits = Digits::new(dir.path());

        digits.publish(&list());
        assert_eq!(
            fs::read_to_string(&file).unwrap_or_default(),
            r#"{"b":1,"a":2}"#
        );

        let mut reversed = list();
        reversed.reverse();
        digits.publish(&reversed);
        assert_eq!(
            fs::read_to_string(&file).unwrap_or_default(),
            r#"{"a":1,"b":2}"#
        );
    }

    #[test]
    fn a_meta_dir_that_does_not_exist_is_made() {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path().join("deep").join("meta");

        Digits::new(&meta).publish(&list());

        assert_eq!(
            fs::read_to_string(meta.join("sidebar-digits.json")).unwrap_or_default(),
            r#"{"b":1,"a":2}"#
        );
    }
}
