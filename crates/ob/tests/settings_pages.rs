//! Every row of the Settings screen names a key the real settings report lists, so none reads or saves nothing.

use ob_config::{Registry, read_settings};
use ob_gui_views::{Control, SETTINGS_PAGES};
use pretty_assertions::assert_eq;

#[test]
fn every_settings_row_names_a_key_the_report_lists() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let config = root.path().join("config.yml");
    std::fs::write(&config, "")?;

    let report = read_settings(
        &config,
        &Registry::new(&ob::sections::all()),
        &|_| None,
        ob_provider_all::PROVIDERS.vocabulary(),
    )?;
    let missing: Vec<&str> = SETTINGS_PAGES
        .iter()
        .flat_map(|page| page.settings)
        // the card states table edits rows of a list the report has no entry for until one is set
        .filter(|setting| setting.control != Control::States)
        .map(|setting| setting.key)
        .filter(|key| !report.settings.iter().any(|entry| entry.key == *key))
        .collect();

    assert_eq!(missing, Vec::<&str>::new());

    Ok(())
}
