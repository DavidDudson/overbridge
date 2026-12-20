//! The pane's decorators: the input key, who starts a run and what a record gives back.

#[cfg(test)]
mod cases {
    use std::cell::Cell;
    use std::rc::Rc;

    use ob_sidebar::{InputRepo, InputRow};
    use ob_sidebar_run::{DecoratorSpec, DecoratorWiring, Decorators, input_key};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn row(name: &str, item: Option<&str>, title: &str, repos: Vec<InputRepo>) -> InputRow {
        InputRow {
            name: name.to_owned(),
            item: item.map(str::to_owned),
            title: title.to_owned(),
            agent: Some("busy".to_owned()),
            lane: Some("working".to_owned()),
            repos,
        }
    }

    fn rows() -> Vec<InputRow> {
        vec![
            row(
                "a",
                Some("T-1"),
                "Alpha",
                vec![InputRepo {
                    repo: "r".to_owned(),
                    branch: Some("b".to_owned()),
                    pr: Some(3),
                }],
            ),
            row("b", None, "Beta", Vec::new()),
        ]
    }

    fn wiring(claims: &Rc<Cell<u32>>) -> DecoratorWiring<'static> {
        let counted = Rc::clone(claims);

        DecoratorWiring {
            specs: Box::new(|| {
                vec![DecoratorSpec {
                    id: "rank".to_owned(),
                    timeout_seconds: 10,
                    refresh_seconds: 60,
                    groups: Vec::new(),
                }]
            }),
            alive: Box::new(|_pid| true),
            token: Box::new(move || {
                counted.set(counted.get().saturating_add(1));

                format!("token-{}", counted.get())
            }),
            now_ms: Box::new(|| 1_000_000.0),
        }
    }

    fn json_at(path: &std::path::Path) -> Value {
        serde_json::from_slice(&std::fs::read(path).expect("read")).expect("json")
    }

    #[test]
    fn the_input_key_is_the_sha1_of_what_a_decorator_is_keyed_by() {
        assert_eq!(
            input_key(&rows()),
            "1bd90b545b9b4428726ac2dd249e1eb0b4062434"
        );
    }

    #[test]
    fn a_due_decorator_is_claimed_and_started_once_per_input() {
        let dir = tempfile::tempdir().expect("tempdir");
        let claims = Rc::new(Cell::new(0));
        let program = [
            "sh".to_owned(),
            "-c".to_owned(),
            "exit 0".to_owned(),
            "x".to_owned(),
        ];
        let mut decorators = Decorators::new(dir.path(), &program, wiring(&claims));
        let ids = decorators.ids();

        assert_eq!(ids, ["rank"]);
        assert!(decorators.tick(&ids, &rows()).is_empty());

        let folder = dir.path().join("decorators");

        assert_eq!(
            json_at(&folder.join("rank.started.json")),
            json!({ "key": input_key(&rows()), "at": 1_000_000.0 })
        );
        assert_eq!(
            json_at(&folder.join("rank.input.json"))["input"]["workspaces"][0]["name"],
            "a"
        );
        assert_eq!(
            json_at(&folder.join("rank.lock").join("owner.json"))["token"],
            "token-1"
        );
        decorators.tick(&ids, &rows());
        assert_eq!(claims.get(), 1);
    }

    #[test]
    fn a_decorator_that_cannot_start_keeps_its_rows_and_says_why() {
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("decorators");

        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(
            folder.join("rank.json"),
            r#"{ "key": "old", "at": 5, "rows": { "w": { "sort": 1 } } }"#,
        )
        .expect("record");

        let mut decorators = Decorators::new(dir.path(), &[], wiring(&Rc::new(Cell::new(0))));
        let records = decorators.tick(&["rank".to_owned()], &rows());
        let record = records.get("rank").expect("record");

        assert_eq!(
            record.error.as_deref(),
            Some("could not start: no overbridge command")
        );
        assert_eq!(record.rows.get("w").and_then(|found| found.sort), Some(1.0));
        assert!(!folder.join("rank.lock").exists());
    }

    #[test]
    fn a_held_lock_is_left_alone_until_its_run_is_gone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lock = dir.path().join("decorators").join("rank.lock");

        std::fs::create_dir_all(&lock).expect("lock");
        std::fs::write(
            lock.join("owner.json"),
            r#"{ "token": "theirs", "at": 1000000, "pid": 7 }"#,
        )
        .expect("owner");

        let claims = Rc::new(Cell::new(0));
        let mut decorators = Decorators::new(
            dir.path(),
            &[
                "sh".to_owned(),
                "-c".to_owned(),
                "exit 0".to_owned(),
                "x".to_owned(),
            ],
            wiring(&claims),
        );

        decorators.tick(&["rank".to_owned()], &rows());
        assert_eq!(
            (
                claims.get(),
                json_at(&lock.join("owner.json"))["token"].clone()
            ),
            (0, json!("theirs"))
        );
    }
}
