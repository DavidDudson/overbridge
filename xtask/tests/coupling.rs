//! The coupling rules: module cycles, fan-out, pub budget, trait and file ceilings. Each has an ok input
//! that passes and a bad one that fails with `path:line rule-id message`, written out literally.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use xtask::Violation;
use xtask::config::{ArchConfig, Ceilings, FileLines};
use xtask::rules::ratchet::Counted;
use xtask::rules::{files, layers, modules, shape, visibility};
use xtask::source::SourceFile;
use xtask::workspace::parse_metadata;

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(rel)
}

fn text(rel: &str) -> Result<String, String> {
    fs::read_to_string(fixture(rel)).map_err(|err| format!("{rel}: {err}"))
}

fn source(rel: &str) -> Result<SourceFile, String> {
    SourceFile::parse(rel, &text(rel)?).map_err(|violation| violation.to_string())
}

fn show(found: impl IntoIterator<Item = Violation>) -> Vec<String> {
    found
        .into_iter()
        .map(|violation| violation.to_string())
        .collect()
}

fn limits(default: usize, crates: &[(&str, usize)]) -> Ceilings {
    Ceilings {
        default,
        crates: crates
            .iter()
            .map(|(key, value)| ((*key).to_owned(), *value))
            .collect(),
    }
}

fn crate_sources(dir: &str) -> Result<Vec<SourceFile>, String> {
    ["lib", "a", "b", "c"]
        .iter()
        .map(|name| source(&format!("{dir}/modules/src/{name}.rs")))
        .collect()
}

fn cycle_findings(dir: &str, ceiling: &Ceilings) -> Result<Vec<String>, String> {
    let files = crate_sources(dir)?;
    let groups = modules::cycles(&modules::graph(&format!("{dir}/modules/src"), &files));
    let manifest = format!("{dir}/Cargo.toml");
    Ok(show(modules::check(
        &[modules::counted("demo", &manifest, &groups)],
        ceiling,
    )))
}

#[test]
fn module_cycles() -> Result<(), String> {
    let none = limits(0, &[]);
    assert_eq!(
        cycle_findings("ok", &none)?,
        Vec::<String>::new(),
        "a self-edge, a chain and a #[cfg(test)] back-edge are not cycles"
    );
    assert_eq!(
        cycle_findings("bad", &none)?,
        [
            "bad/Cargo.toml:1 module-cycle demo has 2 modules in import cycles, ceiling 0; reduce it, or raise [module-cycles] in arch/arch.toml in this diff; cycles: [a <-> b]"
        ],
        "a imports b and b imports a; c only imports"
    );
    assert_eq!(
        cycle_findings("bad", &limits(0, &[("demo", 2)]))?,
        Vec::<String>::new(),
        "a ceiling at today's count admits it"
    );
    assert_eq!(
        cycle_findings("bad", &limits(0, &[("demo", 4), ("ghost", 1)]))?,
        [
            "arch/arch.toml:1 module-cycle-stale [module-cycles] gives demo 4 modules in import cycles but it has 2; lower the ceiling to 2",
            "arch/arch.toml:1 module-cycle-stale [module-cycles] names ghost, which is not in the workspace",
        ],
        "a loose or orphan ceiling must come down"
    );
    Ok(())
}

#[test]
fn module_of_maps_files_to_top_level_modules() {
    let table = [
        ("crates/x/src/lib.rs", None),
        ("crates/x/src/main.rs", None),
        ("crates/x/src/bin/tool.rs", None),
        ("crates/x/src/daemon.rs", Some("daemon")),
        ("crates/x/src/daemon/inner.rs", Some("daemon")),
        ("crates/x/src/daemon/mod.rs", Some("daemon")),
    ];
    for (path, want) in table {
        assert_eq!(
            modules::module_of("crates/x/src", path).as_deref(),
            want,
            "{path}"
        );
    }
}

fn pub_findings(file: &str, items: &Ceilings, mods: &Ceilings) -> Result<Vec<String>, String> {
    let surface = visibility::surface(&source(file)?);
    let at = |actual| Counted {
        krate: "demo",
        manifest: "demo/Cargo.toml",
        actual,
        detail: String::new(),
    };
    let mut out = show(visibility::check_items(&[at(surface.items.len())], items));
    out.extend(show(visibility::check_mods(&[at(surface.modules)], mods)));
    Ok(out)
}

#[test]
fn pub_budget() -> Result<(), String> {
    assert_eq!(
        visibility::surface(&source("ok/visibility.rs")?),
        visibility::Surface::default(),
        "pub(crate), private and #[cfg(test)] items are not public"
    );
    let bad = visibility::surface(&source("bad/visibility.rs")?);
    assert_eq!(
        bad.items,
        ["deep", "Wide", "open", "N", "free"],
        "bad items"
    );
    assert_eq!(bad.modules, 1, "bad modules");
    assert_eq!(
        pub_findings("bad/visibility.rs", &limits(5, &[]), &limits(1, &[]))?,
        Vec::<String>::new(),
        "at the ceiling"
    );
    assert_eq!(
        pub_findings("bad/visibility.rs", &limits(0, &[]), &limits(0, &[]))?,
        [
            "demo/Cargo.toml:1 pub-budget demo has 5 pub items, ceiling 0; reduce it, or raise [pub-budget] in arch/arch.toml in this diff",
            "demo/Cargo.toml:1 pub-mod demo has 1 pub mod items, ceiling 0; reduce it, or raise [pub-mod] in arch/arch.toml in this diff",
        ],
        "over"
    );
    assert_eq!(
        pub_findings(
            "bad/visibility.rs",
            &limits(0, &[("demo", 9)]),
            &limits(1, &[])
        )?,
        [
            "arch/arch.toml:1 pub-budget-stale [pub-budget] gives demo 9 pub items but it has 5; lower the ceiling to 5"
        ],
        "a loose ceiling must come down"
    );
    Ok(())
}

fn fan_out_findings(dir: &str) -> Result<Vec<String>, String> {
    let config = ArchConfig::parse("arch.toml", &text(&format!("{dir}/fan-out.toml"))?)
        .map_err(|err| err.to_string())?;
    let crates = parse_metadata(&text("ok/layers/metadata.json")?, Path::new("/r"))
        .map_err(|err| err.to_string())?;
    Ok(show(layers::fan_out(&crates, &config)))
}

#[test]
fn fan_out_ceilings() -> Result<(), String> {
    assert_eq!(
        fan_out_findings("ok")?,
        Vec::<String>::new(),
        "a has one dependency, ceiling 1"
    );
    assert_eq!(
        fan_out_findings("bad")?,
        [
            "a/Cargo.toml:1 fan-out a has 1 workspace dependencies, ceiling 0; reduce it, or raise [fan-out] in arch/arch.toml in this diff; depends on b",
            "arch/arch.toml:1 fan-out-stale [fan-out] gives b 2 workspace dependencies but it has 0; lower the ceiling to 0",
            "arch/arch.toml:1 fan-out-stale [fan-out] names ghost, which is not in the workspace",
        ],
        "over, loose and orphan"
    );
    Ok(())
}

#[test]
fn trait_ceilings_only_go_down() -> Result<(), String> {
    let sizes = shape::trait_sizes(&[source("bad/shape.rs")?], "demo");
    let at = |entries: &[(&str, usize)]| -> BTreeMap<String, usize> {
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), *value))
            .collect()
    };
    assert_eq!(
        show(shape::trait_ceilings_stale(
            &sizes,
            &at(&[("demo::Big", 6)])
        )),
        Vec::<String>::new(),
        "ceiling equals size"
    );
    assert_eq!(
        show(shape::trait_ceilings_stale(
            &sizes,
            &at(&[("demo::Big", 9), ("demo::Gone", 7)])
        )),
        [
            "arch/arch.toml:1 trait-size-stale [trait-size] gives demo::Big 9 required methods but it has 6; lower the ceiling to 6",
            "arch/arch.toml:1 trait-size-stale [trait-size] names demo::Gone, which is not a trait in the workspace",
        ],
        "loose and orphan"
    );
    Ok(())
}

fn lines(entries: &[(&str, usize)]) -> Vec<(String, usize)> {
    entries
        .iter()
        .map(|(path, count)| ((*path).to_owned(), *count))
        .collect()
}

#[test]
fn file_line_ceilings() {
    let limits = FileLines {
        max: 100,
        allow: BTreeMap::from([
            ("big.rs".to_owned(), 300),
            ("loose.rs".to_owned(), 300),
            ("fits.rs".to_owned(), 300),
            ("gone.rs".to_owned(), 50),
        ]),
    };
    let found = files::check(
        &lines(&[
            ("ok.rs", 100),
            ("long.rs", 101),
            ("big.rs", 300),
            ("loose.rs", 250),
            ("fits.rs", 90),
        ]),
        &limits,
    );
    assert_eq!(
        show(found),
        [
            "long.rs:1 file-lines 101 lines, at most 100; split the file, or raise [file-lines.allow] in arch/arch.toml in this diff",
            "loose.rs:1 file-lines-stale 250 lines but its ceiling is 300; lower its [file-lines.allow] entry to 250",
            "fits.rs:1 file-lines-stale 90 lines but its ceiling is 300; remove its [file-lines.allow] entry, the default 100 fits",
            "arch/arch.toml:1 file-lines-stale [file-lines.allow] names gone.rs, which does not exist",
        ],
        "over, loose, fits the default, orphan"
    );
    assert_eq!(
        files::longest(&lines(&[("a.rs", 10), ("b.rs", 700), ("c.rs", 900)]), 600),
        lines(&[("c.rs", 900), ("b.rs", 700)]),
        "longest first"
    );
}
