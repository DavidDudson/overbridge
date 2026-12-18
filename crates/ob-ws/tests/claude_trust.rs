//! Claude folder trust against what `src/claude-trust.ts` wrote: each folder of `golden/claude-trust` is one run of the
//! TypeScript module (`cmd`: the operation and folder, `input.json`: the config before, `output.json`: the config after,
//! `messages.txt`: the warnings and the refusal). `<root>` stands for the workspaces root and `<config>` for the config file.

use std::fs;
use std::path::{Path, PathBuf};

use ob_ws::{trust_folder, untrust_folder};
use pretty_assertions::assert_eq;

const CASES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/claude-trust");

fn read(case: &Path, name: &str) -> Option<String> {
    fs::read_to_string(case.join(name)).ok()
}

fn case_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(CASES)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    dirs.sort();

    dirs
}

#[test]
fn the_golden_cases_exist() {
    assert_eq!(case_dirs().len(), 24);
}

#[test]
fn each_run_leaves_the_config_and_messages_the_typescript_left() {
    for case in case_dirs() {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        let sandbox = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(sandbox.path()).unwrap();
        let root = top.join("ws");
        let config = top.join("home/.claude.json");
        fs::create_dir_all(root.join("w1")).unwrap();
        fs::create_dir_all(root.join("w2")).unwrap();
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        let real = |text: &str| text.replace("<root>", &root.display().to_string());
        let tokens = |text: &str| {
            text.replace(&root.display().to_string(), "<root>")
                .replace(&config.display().to_string(), "<config>")
        };
        if let Some(input) = read(&case, "input.json") {
            fs::write(&config, real(&input)).unwrap();
        }
        let command = read(&case, "cmd").unwrap();
        let (operation, folder) = command.trim_end().split_once(' ').unwrap();
        let messages = std::cell::RefCell::new(String::new());
        let warn = |text: &str| messages.borrow_mut().push_str(&format!("warn {}\n", tokens(text)));
        let dir = PathBuf::from(real(folder));

        let done = match operation {
            "trust" => trust_folder(&config, &root, &dir, &warn),
            "untrust" => untrust_folder(&config, &root, &dir, &warn),
            other => panic!("{name}: unknown operation {other}"),
        };
        if let Err(fault) = done {
            messages
                .borrow_mut()
                .push_str(&format!("error {}\n", tokens(&fault.to_string())));
        }

        assert_eq!(
            fs::read_to_string(&config).ok().map(|text| tokens(&text)),
            read(&case, "output.json"),
            "{name}: config"
        );
        assert_eq!(
            *messages.borrow(),
            read(&case, "messages.txt").unwrap(),
            "{name}: messages"
        );
        let leftovers: Vec<_> = fs::read_dir(config.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(leftovers.len() <= 1, "{name}: temp file left: {leftovers:?}");
    }
}
