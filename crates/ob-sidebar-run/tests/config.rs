//! The root config as the sidebar reads it: its decorators and working hours, kept for 30 s.

#[cfg(test)]
mod cases {
    use std::cell::Cell;
    use std::rc::Rc;

    use ob_sidebar_run::{DecoratorSpec, RootConfig};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    const CONFIG: &str = "decorators:
  - id: rank
    run: ./rank
    timeout-seconds: 20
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
                    refresh_seconds: 60
                },
                DecoratorSpec {
                    id: "both".to_owned(),
                    timeout_seconds: 10,
                    refresh_seconds: 5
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
}
