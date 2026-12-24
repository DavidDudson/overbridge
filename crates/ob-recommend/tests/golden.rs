//! Every case in `golden/cases.json` was recorded from the removed TypeScript command over a fixture folder: the arguments, the
//! files before, and what it printed, how it exited and which files it left behind.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;

use ob_recommend::{Reply, run};
use pretty_assertions::assert_eq;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    args: Vec<String>,
    gated: bool,
    files: BTreeMap<String, String>,
    links: BTreeMap<String, String>,
    code: i32,
    stdout: String,
    error: Option<String>,
    after: BTreeMap<String, String>,
}

type Res<T> = Result<T, Box<dyn Error>>;

fn cases() -> Res<Vec<Case>> {
    let text = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/cases.json"
    ))?;

    Ok(serde_json::from_str(&text)?)
}

fn lay_out(dir: &Path, case: &Case) -> Res<()> {
    for (file, text) in &case.files {
        let path = dir.join(file);

        fs::create_dir_all(path.parent().ok_or("a file with no folder")?)?;
        fs::write(path, text)?;
    }

    for (link, target) in &case.links {
        std::os::unix::fs::symlink(target, dir.join(link))?;
    }

    Ok(())
}

fn left_behind(dir: &Path, case: &Case) -> Res<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();

    for entry in fs::read_dir(dir)? {
        let name = entry?
            .file_name()
            .into_string()
            .map_err(|_name| "a name that is not utf-8")?;

        if name != "p.json" && !case.links.contains_key(&name) {
            found.insert(name.clone(), fs::read_to_string(dir.join(&name))?);
        }
    }

    Ok(found)
}

#[test]
fn every_case_is_what_the_typescript_command_did() -> Res<()> {
    let all = cases()?;

    assert_eq!(
        all.len(),
        33,
        "a case was added or lost: record the new one from TypeScript"
    );

    for case in all {
        let dir = tempfile::tempdir()?;
        let shown = dir
            .path()
            .to_str()
            .ok_or("a path that is not utf-8")?
            .to_owned();

        lay_out(dir.path(), &case)?;

        let reply = run(&case.args, case.gated, dir.path());
        let want = match &case.error {
            Some(message) => Reply {
                code: 1,
                stdout: String::new(),
                stderr: format!("overbridge: {}\n", message.replace("<cwd>", &shown)),
            },
            None => Reply {
                code: case.code,
                stdout: case.stdout.clone(),
                stderr: String::new(),
            },
        };

        assert_eq!(reply, want, "{}", case.name);
        assert_eq!(
            left_behind(dir.path(), &case)?,
            case.after,
            "{}: files",
            case.name
        );
    }

    Ok(())
}
