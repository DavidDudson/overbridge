//! The generated config files must match the section structs: `config.sections.schema.json`,
//! `config.sections.example.yml` and `docs/config-sections-reference.md`. `OB_CONFIG_BLESS=1 cargo test -p ob`
//! rewrites them (the pattern of `OB_PROTO_BLESS` in `ob-proto`).

use std::path::PathBuf;

use ob::sections;

fn repo_file(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

fn check(rel: &str, want: &str) -> Result<(), String> {
    let path = repo_file(rel);

    if std::env::var_os("OB_CONFIG_BLESS").is_some() {
        return std::fs::write(&path, want).map_err(|error| format!("{rel}: {error}"));
    }

    let have = std::fs::read_to_string(&path).map_err(|error| format!("{rel}: {error}"))?;

    if have == want {
        Ok(())
    } else {
        Err(format!(
            "{rel} is out of date: run OB_CONFIG_BLESS=1 cargo test -p ob"
        ))
    }
}

#[test]
fn the_generated_schema_matches_the_checked_in_file() -> Result<(), String> {
    let text = serde_json::to_string_pretty(&sections::registry().schema_fragment())
        .map_err(|error| error.to_string())?;

    check("config.sections.schema.json", &format!("{text}\n"))
}

#[test]
fn the_generated_example_matches_the_checked_in_file() -> Result<(), String> {
    check(
        "config.sections.example.yml",
        &ob_config::example_yaml(&sections::registry()),
    )
}

#[test]
fn the_generated_reference_matches_the_checked_in_file() -> Result<(), String> {
    check(
        "docs/config-sections-reference.md",
        &ob_config::reference_markdown(&sections::registry()),
    )
}

#[test]
fn config_show_sources_matches_the_golden_for_an_empty_config() -> Result<(), String> {
    check(
        "crates/ob/tests/golden/config-show-sources.txt",
        &sections::registry().effective(&[]).render_sources(),
    )
}

#[test]
fn the_legacy_parsers_let_exactly_the_linked_sections_through() {
    let linked: Vec<&str> = sections::all()
        .iter()
        .map(ob_cli::SectionInfo::name)
        .collect();

    assert_eq!(
        linked,
        ob_config::SECTION_NAMES,
        "ob_config::SECTION_NAMES must list the linked sections"
    );
}

#[test]
fn every_section_validates_its_own_defaults() {
    let registry = sections::registry();
    let defaults = registry.effective(&[]);
    let layer = ob_cli::Registry::default();

    assert!(layer.is_empty());
    assert_eq!(
        registry.problems(&[ob_config::Layer {
            source: ob_config::Source::Root,
            value: defaults.value().clone()
        }]),
        Vec::<String>::new()
    );
}
