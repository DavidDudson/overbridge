//! Claude folder trust against what `src/claude-trust.ts` wrote: each folder of `golden/claude-trust` is one run of the
//! TypeScript module (`cmd`: the operation and folder, `input.json`: the config before, `output.json`: the config after,
//! `messages.txt`: the warnings and the refusal). `<root>` stands for the workspaces root and `<config>` for the config file.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use ob_ws::{trust_folder, untrust_folder};
use pretty_assertions::assert_eq;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const CASES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/claude-trust");

fn read(case: &Path, name: &str) -> Option<String> {
    fs::read_to_string(case.join(name)).ok()
}

fn case_dirs() -> Res<Vec<PathBuf>> {
    let mut dirs = fs::read_dir(CASES)?
        .map(|entry| entry.map(|found| found.path()))
        .collect::<Result<Vec<PathBuf>, _>>()?;
    dirs.sort();

    Ok(dirs)
}

#[test]
fn the_golden_cases_exist() -> Res<()> {
    assert_eq!(case_dirs()?.len(), 24);

    Ok(())
}

#[test]
fn each_run_leaves_the_config_and_messages_the_typescript_left() -> Res<()> {
    for case in case_dirs()? {
        let name = case
            .file_name()
            .ok_or("no name")?
            .to_string_lossy()
            .into_owned();
        let sandbox = tempfile::tempdir()?;
        let top = fs::canonicalize(sandbox.path())?;
        let root = top.join("ws");
        let config = top.join("home/.claude.json");
        fs::create_dir_all(root.join("w1"))?;
        fs::create_dir_all(root.join("w2"))?;
        fs::create_dir_all(config.parent().ok_or("no parent")?)?;
        let real = |text: &str| text.replace("<root>", &root.display().to_string());
        let tokens = |text: &str| {
            text.replace(&root.display().to_string(), "<root>")
                .replace(&config.display().to_string(), "<config>")
        };
        if let Some(input) = read(&case, "input.json") {
            fs::write(&config, real(&input))?;
        }
        let command = read(&case, "cmd").ok_or("no cmd")?;
        let (operation, folder) = command.trim_end().split_once(' ').ok_or("bad cmd")?;
        let messages = std::cell::RefCell::new(String::new());
        let warn = |text: &str| {
            messages
                .borrow_mut()
                .write_fmt(format_args!("warn {}\n", tokens(text)))
                .unwrap_or_default()
        };
        let dir = PathBuf::from(real(folder));

        let done = match operation {
            "trust" => trust_folder(&config, &root, &dir, &warn),
            "untrust" => untrust_folder(&config, &root, &dir, &warn),
            other => panic!("{name}: unknown operation {other}"),
        };
        if let Err(fault) = done {
            messages
                .borrow_mut()
                .write_fmt(format_args!("error {}\n", tokens(&fault.to_string())))?;
        }

        assert_eq!(
            fs::read_to_string(&config).ok().map(|text| tokens(&text)),
            read(&case, "output.json"),
            "{name}: config"
        );
        assert_eq!(
            *messages.borrow(),
            read(&case, "messages.txt").ok_or("no messages")?,
            "{name}: messages"
        );
        let leftovers = fs::read_dir(config.parent().ok_or("no parent")?)?
            .map(|entry| entry.map(|found| found.file_name()))
            .collect::<Result<Vec<_>, _>>()?;
        assert!(
            leftovers.len() <= 1,
            "{name}: temp file left: {leftovers:?}"
        );
    }

    Ok(())
}
