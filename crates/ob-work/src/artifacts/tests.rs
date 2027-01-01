//! `artifacts` against golden output: `tests/golden/artifacts/cases.json` is what `overbridge artifacts` prints
//! and writes over `fixture.json` with a fixed clock.
//!
//! The fixture path is fixed because artifact ids hash file paths.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use ob_cli::Env;
use pretty_assertions::assert_eq;
use serde_json::Value;

use super::{Host, run};
use crate::{Exit, Io};

type Res<T> = Result<T, Box<dyn Error>>;

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/artifacts")
}

fn read(name: &str) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        golden().join(name),
    )?)?)
}

fn text<'a>(value: &'a Value, key: &str) -> Res<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("no {key}").into())
}

fn build(spec: &Value) -> Res<PathBuf> {
    let root = PathBuf::from(text(spec, "root")?);
    drop(std::fs::remove_dir_all(&root));

    for file in spec
        .get("files")
        .and_then(Value::as_array)
        .ok_or("no files")?
    {
        let path = root.join(text(file, "path")?);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?)?;
        std::fs::write(&path, text(file, "content")?)?;
        let seconds = file
            .get("mtime")
            .and_then(Value::as_u64)
            .ok_or("no mtime")?;
        std::fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(
                UNIX_EPOCH
                    .checked_add(Duration::from_secs(seconds))
                    .ok_or("time")?,
            )?;
    }

    Ok(root)
}

fn listing(dir: &Path, out: &mut Vec<PathBuf>) -> Res<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            listing(&path, out)?;
        } else {
            out.push(path);
        }
    }

    Ok(())
}

#[test]
fn every_recorded_case_prints_and_writes_what_typescript_did() -> Res<()> {
    let spec = read("fixture.json")?;
    let now = spec.get("now").and_then(Value::as_u64).ok_or("no now")?;

    for case in read("cases.json")?.as_array().ok_or("no cases")? {
        let root = build(&spec)?;
        let mut before = Vec::new();
        listing(&root, &mut before)?;
        let args: Vec<String> = case
            .get("args")
            .and_then(Value::as_array)
            .ok_or("no args")?
            .iter()
            .filter_map(|word| word.as_str().map(str::to_owned))
            .collect();
        let words: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
        let env = Env {
            root: root.clone(),
            cwd: root.clone(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let host = Host {
            claude: Some(root.join("claude")),
            columns: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            &host,
            &words,
            &mut Io {
                now_ms: now,
                out: &mut out,
                err: &mut err,
            },
        );
        let mut after = Vec::new();
        listing(&root, &mut after)?;
        let mut added: Vec<Value> = after
            .iter()
            .filter(|path| !before.contains(path))
            .map(|path| {
                let content = std::fs::read_to_string(path).unwrap_or_default();
                serde_json::json!({"path": path.to_string_lossy(), "content": content})
            })
            .collect();
        added.sort_by_key(Value::to_string);

        assert_eq!(
            String::from_utf8(out)?,
            text(case, "stdout")?,
            "{args:?} stdout"
        );
        assert_eq!(
            String::from_utf8(err)?,
            text(case, "stderr")?,
            "{args:?} stderr"
        );
        let code = case.get("exit").and_then(Value::as_i64).ok_or("no exit")?;
        assert_eq!(exit, Exit::Code(i32::try_from(code)?), "{args:?} exit");
        assert_eq!(
            Value::Array(added),
            case.get("added").cloned().ok_or("no added")?,
            "{args:?} files"
        );
    }

    drop(std::fs::remove_dir_all(text(&spec, "root")?));

    Ok(())
}
