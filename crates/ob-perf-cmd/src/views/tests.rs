use std::path::Path;

use ob_history::deps::Deps;
use ob_history::perf;
use serde_json::Value;

use super::load;

const NOW: f64 = 1_760_000_000_000.5;

/// A copy of `from` under `to`, every time and duration in it given a fraction.
fn copy_fractional(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_fractional(&entry.path(), &target)?;
            continue;
        }
        let text = std::fs::read_to_string(entry.path())?;
        let lines: Vec<String> = text
            .lines()
            .zip([0.125, 0.25, 0.375].into_iter().cycle())
            .map(|(line, fraction)| {
                serde_json::from_str::<Value>(line).map_or_else(
                    |_| line.to_owned(),
                    |mut record| {
                        add(&mut record, fraction);
                        record.to_string()
                    },
                )
            })
            .collect();
        std::fs::write(target, lines.join("\n"))?;
    }

    Ok(())
}

fn add(value: &mut Value, fraction: f64) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                match inner.as_f64() {
                    Some(number) if key == "at" || key.ends_with("Ms") => {
                        *inner = Value::from(number + fraction);
                    }
                    _ => add(inner, fraction),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| add(item, fraction)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[test]
fn a_command_row_without_a_longest_run_or_a_failure_count_loads() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let file = dir.path().join("perf.json");
    let row = r#"{"source":"bash","label":"ls","cls":"other","count":1,"ms":1.5,"queuedMs":0,"fulls":[],"ctx":0,"ctxN":0}"#;
    std::fs::write(
        &file,
        format!(r#"{{"windows":{{"1h":{{"commands":[{row}]}}}}}}"#),
    )
    .unwrap_or_else(|err| panic!("{err}"));

    assert_eq!(load(&file).err(), None);
}

#[test]
fn what_the_writer_makes_of_fractional_times_loads() {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ob-history/tests/golden/perf");
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    copy_fractional(&golden.join("meta"), dir.path()).unwrap_or_else(|err| panic!("{err}"));
    let deps: Deps = std::fs::read_to_string(golden.join("deps.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| panic!("deps.json"));
    let views = perf::compute(dir.path(), &deps, NOW).unwrap_or_else(|err| panic!("{err}"));
    let file = dir.path().join("perf.json");
    std::fs::write(&file, views.to_string()).unwrap_or_else(|err| panic!("{err}"));

    assert_eq!(load(&file).err(), None);
}

#[test]
fn the_task_rows_of_a_window_load() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let file = dir.path().join("perf.json");
    std::fs::write(
        &file,
        r#"{"windows":{"1h":{"tasks":[{"ws":"a","left":2,"blocked":0,"acsMet":1,"acsSkipped":0,"acsOpen":3,"removed":true}]}}}"#,
    )
    .unwrap_or_else(|err| panic!("{err}"));

    let views = load(&file).unwrap_or_else(|err| panic!("{err}"));
    let row = views
        .windows
        .get("1h")
        .and_then(|window| window.tasks.first())
        .unwrap_or_else(|| panic!("no task row"));

    assert_eq!(
        (row.ws.as_str(), row.acs_met, row.removed),
        ("a", 1.0, true)
    );
}
