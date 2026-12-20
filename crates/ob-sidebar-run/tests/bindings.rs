//! The key bindings: what a press runs, what a prompt asks and what the footer says after.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::rc::Rc;

    use ob_bindings::KeyBinding;
    use ob_sidebar::{BindingHost as _, BusyVerb, Footer, Input};
    use ob_sidebar_run::{Facts, MuxBindings, own_item};
    use pretty_assertions::assert_eq;

    fn binding(
        key: &str,
        label: &str,
        run: Option<&str>,
        send: Option<&str>,
        prompt: Option<&str>,
    ) -> KeyBinding {
        KeyBinding {
            key: key.to_owned(),
            label: label.to_owned(),
            run: run.map(str::to_owned),
            send: send.map(str::to_owned),
            prompt: prompt.map(str::to_owned),
            to: None,
        }
    }

    fn facts(
        list: Vec<KeyBinding>,
        typed: &Rc<RefCell<Vec<String>>>,
        waiting: bool,
    ) -> Facts<'static> {
        let record = Rc::clone(typed);

        Facts {
            reload: Box::new(move || (list.clone(), None)),
            item: Box::new(|| Some("T-1".to_owned())),
            iceboxed: Box::new(|_ws| false),
            waiting: Box::new(move |_ws| waiting),
            type_text: Box::new(move |ws, text| {
                record.borrow_mut().push(format!("{ws}: {text}"));

                Ok(())
            }),
            env: Vec::new(),
        }
    }

    fn settle(host: &mut MuxBindings<'_>) -> Footer {
        for _spin in 0..2_000_000 {
            if let Some(footer) = host.finished() {
                return footer;
            }

            std::thread::yield_now();
        }

        Footer::Idle
    }

    fn keys(text: &str) -> Vec<Input> {
        text.chars()
            .map(|letter| Input::Key {
                key: letter.to_string(),
            })
            .chain([Input::Key {
                key: "enter".to_owned(),
            }])
            .collect()
    }

    #[test]
    fn a_run_binding_gets_its_target_and_ends_with_its_outcome() {
        let dir = tempfile::tempdir().expect("tempdir");
        let typed = Rc::new(RefCell::new(Vec::new()));
        let list = vec![
            binding(
                "x",
                "mark",
                Some("test \"$OVERBRIDGE_NAME $OVERBRIDGE_ITEM\" = 'w T-1'"),
                None,
                None,
            ),
            binding("y", "fail", Some("echo broke >&2; exit 3"), None, None),
        ];
        let mut host = MuxBindings::new("w", dir.path(), &[], facts(list, &typed, false));

        assert_eq!(
            host.binding_press("x"),
            Some(Footer::Busy {
                id: "mark".to_owned(),
                verb: Some(BusyVerb::Running)
            })
        );
        assert!(host.binding_busy());
        assert_eq!(
            settle(&mut host),
            Footer::Note {
                message: "mark: done".to_owned()
            }
        );
        assert!(host.binding_press("y").is_some());
        assert_eq!(
            settle(&mut host),
            Footer::Error {
                message: "fail: broke".to_owned()
            }
        );
        assert_eq!(host.binding_press("z"), None);
    }

    #[test]
    fn a_send_binding_types_into_the_row_and_refuses_what_it_must() {
        let dir = tempfile::tempdir().expect("tempdir");
        let typed = Rc::new(RefCell::new(Vec::new()));
        let list = vec![
            binding("x", "say", None, Some("hello"), None),
            binding("y", "bang", None, Some("!rm"), None),
        ];
        let mut host = MuxBindings::new("w", dir.path(), &[], facts(list.clone(), &typed, false));

        assert_eq!(
            host.binding_press("x"),
            Some(Footer::Note {
                message: "say: sent to w".to_owned()
            })
        );
        assert_eq!(typed.borrow().clone(), ["w: hello"]);
        assert_eq!(host.binding_press("y"), Some(Footer::Error { message: "bang: refused, text starting with '!' would run a shell command outside the guard".to_owned() }));
        assert!(!host.binding_busy());

        let mut asked = MuxBindings::new("w", dir.path(), &[], facts(list, &typed, true));

        assert_eq!(
            asked.binding_press("x"),
            Some(Footer::Error {
                message: "say: w is asking you something; answer it there first".to_owned()
            })
        );
    }

    #[test]
    fn a_prompt_collects_text_and_a_blank_one_does_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let typed = Rc::new(RefCell::new(Vec::new()));
        let list = vec![binding("u", "note", None, Some("say"), Some("what"))];
        let mut host = MuxBindings::new("w", dir.path(), &[], facts(list, &typed, false));

        assert_eq!(
            host.binding_press("u"),
            Some(Footer::Prompt {
                prompt: ob_sidebar::Prompt {
                    text: String::new(),
                    id: None,
                    binding: Some("u".to_owned()),
                    label: Some("what".to_owned()),
                    row: Some("w".to_owned())
                }
            })
        );
        assert_eq!(
            host.binding_feed(&keys("hi")),
            Footer::Note {
                message: "note: sent to w".to_owned()
            }
        );
        assert_eq!(typed.borrow().clone(), ["w: say hi"]);
        assert!(host.binding_press("u").is_some());
        assert_eq!(
            host.binding_feed(&[Input::Key {
                key: "enter".to_owned()
            }]),
            Footer::Error {
                message: "note: nothing typed, so nothing done".to_owned()
            }
        );
    }

    #[test]
    fn a_new_workspace_that_cannot_start_ends_in_an_error_footer() {
        let dir = tempfile::tempdir().expect("tempdir");
        let typed = Rc::new(RefCell::new(Vec::new()));
        let program = [
            "sh".to_owned(),
            "-c".to_owned(),
            "echo 'overbridge: no such repo' >&2; exit 1".to_owned(),
            "x".to_owned(),
        ];
        let mut host =
            MuxBindings::new("w", dir.path(), &program, facts(Vec::new(), &typed, false));

        host.run_start("r", "T-9");
        assert_eq!(
            settle(&mut host),
            Footer::Error {
                message: "no such repo".to_owned()
            }
        );
    }

    #[test]
    fn the_own_item_is_the_card_id_of_the_top_cache() {
        let dir = tempfile::tempdir().expect("tempdir");
        let top = dir.path().join("top");

        std::fs::create_dir_all(&top).expect("folder");

        let item = own_item(dir.path(), "me");

        assert_eq!(item(), None);
        std::fs::write(
            top.join("me.json"),
            r#"{"links":[],"at":7,"headline":"12 fix it"}"#,
        )
        .expect("cache");
        assert_eq!(item().as_deref(), Some("#12"));
        std::fs::write(top.join("me.json"), r#"{"headline":"12 fix it"}"#).expect("cache");
        assert_eq!(item(), None);
    }
}
