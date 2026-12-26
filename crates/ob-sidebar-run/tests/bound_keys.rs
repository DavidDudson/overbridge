//! The bindings source: reload on a changed file, its fault line, and the help keys it lists.

#[cfg(test)]
mod cases {
    use std::cell::{Cell, RefCell};
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    use ob_sidebar::HelpEntry;
    use ob_sidebar_run::{BindingSource, BoundReads, bound_keys, fault_line, has_bindings_block};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn entry(key: &str, word: &str) -> HelpEntry {
        HelpEntry {
            key: key.to_owned(),
            word: word.to_owned(),
        }
    }

    fn block() -> Value {
        json!({
            "sidebar": { "e": { "label": "edit", "run": "true" }, "j": { "label": "taken" } },
            "tickets": { "e": { "label": "open it", "run": "true" } },
            "prs": { "z": { "label": "ping", "send": "hi" } }
        })
    }

    #[test]
    fn help_lists_each_panes_keys_and_skips_owned_ones() {
        let bound = bound_keys(Some(&block()));

        assert_eq!(bound.sidebar, vec![entry("e", "edit")]);
        assert_eq!(
            bound.panes.get("worklist"),
            Some(&vec![entry("e", "open it")])
        );
        assert_eq!(bound.panes.get("prs"), Some(&vec![entry("z", "ping")]));
        assert_eq!(bound_keys(None).sidebar, Vec::new());
    }

    #[test]
    fn fault_is_one_line_naming_the_file_by_base_name() {
        let file = Path::new("/root/config.yml");
        let cases = [
            (
                "bad key\n  at /root/config.yml: nope",
                "Bindings not loaded: bad key; at config.yml: nope",
            ),
            (
                "one\t\ttwo \n\n three  ",
                "Bindings not loaded: one two; three",
            ),
        ];

        for (message, want) in cases {
            assert_eq!(fault_line(message, file), want);
        }
    }

    #[test]
    fn block_is_a_top_level_key() {
        let cases = [
            ("bindings:\n  sidebar: {}", true),
            ("bindings :", true),
            ("  bindings:", false),
            ("other:\n  bindings: 1", false),
        ];

        for (text, want) in cases {
            assert_eq!(has_bindings_block(text), want, "{text}");
        }
    }

    struct World {
        stamp: Rc<Cell<Option<f64>>>,
        loads: Rc<Cell<u32>>,
        outcome: Rc<RefCell<Result<Option<Value>, String>>>,
        block: Rc<Cell<bool>>,
    }

    fn world(outcome: Result<Option<Value>, String>) -> (World, BindingSource<'static>) {
        let made = World {
            stamp: Rc::new(Cell::new(Some(1.0))),
            loads: Rc::new(Cell::new(0)),
            outcome: Rc::new(RefCell::new(outcome)),
            block: Rc::new(Cell::new(true)),
        };
        let (stamp, loads, outcome, block) = (
            Rc::clone(&made.stamp),
            Rc::clone(&made.loads),
            Rc::clone(&made.outcome),
            Rc::clone(&made.block),
        );
        let source = BindingSource::new(
            PathBuf::from("/root/config.yml"),
            BoundReads {
                load: Box::new(move |_| {
                    loads.set(loads.get().saturating_add(1));
                    outcome.borrow().clone()
                }),
                mtime: Box::new(move |_| stamp.get()),
                has_block: Box::new(move |_| block.get()),
            },
        );

        (made, source)
    }

    #[test]
    fn reads_once_until_the_file_changes() {
        let (made, mut source) = world(Ok(Some(block())));

        assert_eq!(source.bindings(), Some(&block()));
        source.reload();
        assert_eq!(made.loads.get(), 1);

        made.stamp.set(Some(2.0));
        *made.outcome.borrow_mut() = Ok(None);
        source.reload();

        assert_eq!(made.loads.get(), 2);
        assert_eq!(source.bindings(), None);
    }

    #[test]
    fn failed_load_keeps_no_bindings_and_a_fault_only_with_a_block() {
        let (made, mut source) = world(Err("boom".to_owned()));

        assert_eq!(source.bindings(), None);
        assert_eq!(source.fault(), Some("Bindings not loaded: boom"));

        made.block.set(false);
        made.stamp.set(Some(2.0));

        assert_eq!(source.reload(), None);
    }

    #[test]
    fn missing_file_loads_nothing() {
        let (made, mut source) = world(Ok(Some(block())));

        made.stamp.set(None);
        source.reload();

        assert_eq!(source.bindings(), None);
        assert_eq!(made.loads.get(), 1);
    }
}
