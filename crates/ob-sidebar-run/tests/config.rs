//! The root config as the sidebar reads it: its decorators and working hours, kept for 30 s.

#[cfg(test)]
mod cases {
    use std::cell::Cell;
    use std::rc::Rc;

    use ob_sidebar_run::{DecoratorSpec, RootConfig, SidebarRunSection};
    use ob_units::{Duration, Millis};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    const CONFIG: &str = "decorators:
  - id: rank
    run: ./rank
    timeout-seconds: 20
    groups: [beta, alpha]
  - id: board
    run: ./board
    lists: [tickets]
  - id: both
    run: ./both
    refresh-seconds: 5
    lists: [prs, workspaces]
working-hours:
  days: [mon, tue]
  start: '09:00'
  end: '17:00'
";

    fn clock(now: &Rc<Cell<f64>>) -> Box<dyn Fn() -> f64> {
        let shared = Rc::clone(now);

        Box::new(move || shared.get())
    }

    #[test]
    fn the_workspaces_decorators_and_the_working_hours_come_from_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("config.yml");

        std::fs::write(&file, CONFIG).expect("write");

        let mut config = RootConfig::new(file, clock(&Rc::new(Cell::new(0.0))));

        assert_eq!(
            config.decorators(),
            [
                DecoratorSpec {
                    id: "rank".to_owned(),
                    timeout_seconds: 20,
                    refresh_seconds: 60,
                    groups: vec!["beta".to_owned(), "alpha".to_owned()]
                },
                DecoratorSpec {
                    id: "both".to_owned(),
                    timeout_seconds: 10,
                    refresh_seconds: 5,
                    groups: Vec::new()
                }
            ]
        );
        assert_eq!(
            config
                .working_hours()
                .and_then(|hours| hours.get("startMin").cloned()),
            Some(json!(540))
        );
    }

    #[test]
    fn a_missing_or_broken_config_has_none_and_a_read_is_kept_for_thirty_seconds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("config.yml");
        let now = Rc::new(Cell::new(1_000.0));
        let mut config = RootConfig::new(file.clone(), clock(&now));

        assert_eq!(
            (config.decorators().len(), config.working_hours()),
            (0, None)
        );
        std::fs::write(&file, CONFIG).expect("write");
        now.set(20_000.0);
        assert_eq!(config.decorators().len(), 0);
        now.set(31_001.0);
        assert_eq!(config.decorators().len(), 2);
        std::fs::write(&file, "decorators: [").expect("write");
        now.set(70_000.0);
        assert_eq!(config.decorators().len(), 0);
    }

    #[test]
    fn the_idle_days_are_the_smallest_a_repo_sets_and_are_kept_for_thirty_seconds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("config.yml");
        let tree = |name: &str, text: &str| {
            let folder = dir.path().join(name);

            std::fs::create_dir_all(&folder).expect("folder");
            std::fs::write(folder.join("overbridge.yml"), text).expect("write");

            (name.to_owned(), folder)
        };
        let repos = vec![
            tree("slow", "icebox:\n  idle-days: 5\n"),
            tree("quick", "icebox:\n  idle-days: 3\n"),
            tree("broken", "icebox: ["),
            tree("silent", "{}\n"),
        ];
        let now = Rc::new(Cell::new(1_000.0));
        let mut config = RootConfig::new(file.clone(), clock(&now));

        std::fs::write(&file, "").expect("write");
        assert_eq!(config.idle_days("ws", || repos.clone()), Some(3.0));
        std::fs::remove_file(repos[1].1.join("overbridge.yml")).expect("remove");
        now.set(20_000.0);
        assert_eq!(config.idle_days("ws", Vec::new), Some(3.0));
        now.set(31_001.0);
        assert_eq!(config.idle_days("ws", || repos.clone()), Some(5.0));
        assert_eq!(config.idle_days("other", Vec::new), None);
    }

    #[test]
    fn the_presence_section_defaults_to_every_10s_with_a_5s_timeout_and_reads_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("config.yml");
        let ms = |millis: u64| Duration::from(Millis::from(millis));
        let config = RootConfig::new(file.clone(), clock(&Rc::new(Cell::new(0.0))));
        let missing = config.section().presence;

        std::fs::write(&file, "sidebar-run:\n  presence:\n    every: 30s\n").expect("write");

        let config = RootConfig::new(file.clone(), clock(&Rc::new(Cell::new(0.0))));
        let set = config.section().presence;

        std::fs::write(&file, "sidebar-run:\n  presence:\n    every: 30\n").expect("write");

        let config = RootConfig::new(file, clock(&Rc::new(Cell::new(0.0))));
        let bad = config.section();

        assert_eq!(
            (
                (missing.every, missing.timeout),
                (set.every, set.timeout),
                bad
            ),
            (
                (ms(10_000), ms(5_000)),
                (ms(30_000), ms(5_000)),
                SidebarRunSection::default()
            )
        );
    }
}
