//! Embeds `changelog/*.md`, so a new entry is one new file and no list to edit.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::{env, fs, io};

fn main() -> io::Result<()> {
    let missing = |name| {
        io::Error::other(
            env::var(name)
                .err()
                .map_or_else(String::new, |why| why.to_string()),
        )
    };
    let dir = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").ok_or_else(|| missing("CARGO_MANIFEST_DIR"))?,
    )
    .join("../../changelog");
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| missing("OUT_DIR"))?);

    println!("cargo::rerun-if-changed={}", dir.display());

    let mut files = fs::read_dir(&dir)?
        .map(|entry| Ok(entry?.path()))
        .collect::<io::Result<Vec<_>>>()?;
    files.retain(|path| {
        path.extension().is_some_and(|ext| ext == "md") && !path.ends_with("_index.md")
    });
    files.sort();

    let mut code = String::from("&[\n");
    for path in &files {
        let id = path.file_stem().unwrap_or_default().to_string_lossy();

        let id = id.escape_default();
        let source = path.display().to_string();

        writeln!(
            code,
            "    (\"{id}\", include_str!(\"{}\")),",
            source.escape_default()
        )
        .map_err(io::Error::other)?;
    }
    code.push(']');

    fs::write(out.join("changelog.rs"), code)
}
