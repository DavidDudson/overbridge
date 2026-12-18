//! Compiles the Rust blocks of docs/rust-style.md and runs their tests.
//!
//! The first plain `rust` block is the `ob_units` library; the rest are joined into `ob_view`,
//! which depends on it. A block tagged `rust,ignore` is shown, not compiled.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

type Result<T = ()> = core::result::Result<T, Box<dyn Error>>;

fn blocks(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    for line in markdown.lines() {
        match (&mut current, line) {
            (None, "```rust") => current = Some(String::new()),
            (Some(_), "```") => out.extend(current.take()),
            (Some(code), _) => {
                code.push_str(line);
                code.push('\n');
            }
            (None, _) => {}
        }
    }
    out
}

fn out_dirs(target: &Path) -> Vec<PathBuf> {
    ["debug", "ci", "release"]
        .iter()
        .filter_map(|profile| fs::read_dir(target.join(profile).join("build")).ok())
        .flatten()
        .filter_map(core::result::Result::ok)
        .filter_map(|krate| fs::read_dir(krate.path()).ok())
        .flatten()
        .filter_map(core::result::Result::ok)
        .map(|hash| hash.path().join("out"))
        .filter(|out| out.is_dir())
        .collect()
}

fn newest_rlib(dirs: &[PathBuf], stem: &str) -> Result<PathBuf> {
    let prefix = format!("lib{stem}-");
    let mut found: Vec<_> = dirs
        .iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flatten()
        .filter_map(core::result::Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with(&prefix)
                && Path::new(&name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("rlib"))
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    found.sort();
    found
        .pop()
        .map(|(_, path)| path)
        .ok_or_else(|| format!("no {stem} rlib under target").into())
}

fn rustc(args: &[&str], deps: &[PathBuf], cwd: &Path) -> Result {
    let bin = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let mut command = Command::new(bin);
    command.args(["--edition", "2024", "-D", "warnings"]);
    for dir in deps {
        command
            .arg("-L")
            .arg(format!("dependency={}", dir.display()));
    }
    let output = command.args(args).current_dir(cwd).output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "rustc {args:?}\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into())
    }
}

#[test]
fn guide_examples_compile_and_pass() -> Result {
    let guide =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/rust-style.md"))?;
    let blocks = blocks(&guide);
    let (units, view) = blocks
        .split_first()
        .ok_or("docs/rust-style.md has no rust blocks")?;
    assert!(
        units.contains("Units and identifiers"),
        "first block must be the units crate"
    );
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let target = tmp.parent().ok_or("no target dir")?;
    let deps = out_dirs(target);
    let work = tmp.join("guide");
    fs::create_dir_all(&work)?;
    fs::write(work.join("units.rs"), units)?;
    fs::write(work.join("view.rs"), view.join("\n"))?;
    let thiserror = newest_rlib(&deps, "thiserror")?;
    let thiserror_arg = format!("thiserror={}", thiserror.display());
    rustc(
        &[
            "--crate-type",
            "lib",
            "--crate-name",
            "ob_units",
            "--extern",
            &thiserror_arg,
            "units.rs",
        ],
        &deps,
        &work,
    )?;
    let units_rlib = work.join("libob_units.rlib");
    let units_arg = format!("ob_units={}", units_rlib.display());
    rustc(
        &[
            "--test",
            "--crate-name",
            "ob_view",
            "--extern",
            &units_arg,
            "--extern",
            &thiserror_arg,
            "view.rs",
            "-o",
            "view-tests",
        ],
        &deps,
        &work,
    )?;
    let run = Command::new(work.join("view-tests")).output()?;
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stdout)
    );
    Ok(())
}

#[test]
fn extracts_only_plain_rust_blocks() {
    let md = "```rust\nA\n```\ntext\n```rust,ignore\nB\n```\n```sh\nC\n```\n```rust\nD\n```\n";
    assert_eq!(blocks(md), vec!["A\n".to_owned(), "D\n".to_owned()]);
}
