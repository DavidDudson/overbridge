//! Every row of the Settings screen names a key the real settings report lists, so none reads or saves nothing.

use ob_config::{Registry, SettingChange, read_settings, save_settings};
use ob_gui_views::{Control, ProfileChoice, RiskProfile, SETTINGS_PAGES, profile_changes};
use ob_proto::gui::ConfigSettings;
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
/// The welcome's batch goes through the real check and save, and the Settings report then shows what it wrote.
#[test]
fn a_profile_saves_around_a_locked_key_and_settings_show_it()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let config = root.path().join("config.yml");
    std::fs::write(&config, "defaults:\n  agent:\n    pr-open: ready\n")?;
    let registry = Registry::new(&ob::sections::all());
    let shown = || -> Result<ConfigSettings, Box<dyn std::error::Error>> {
        let mut report = serde_json::to_value(read_settings(
            &config,
            &registry,
            &|_| None,
            ob_provider_all::PROVIDERS.vocabulary(),
        )?)?;
        // the window gets each value as JSON text
        for entry in report["settings"].as_array_mut().ok_or("settings")? {
            entry["value"] = entry["value"].to_string().into();
        }

        Ok(ConfigSettings {
            settings: serde_json::from_value(report["settings"].take())?,
            ..ConfigSettings::default()
        })
    };

    let hands_off = ProfileChoice::Profile(RiskProfile::HandsOff);
    let batch = profile_changes(&shown()?, Some(hands_off)).ok_or("a batch")?;
    let changes: Vec<SettingChange> = serde_json::from_value(batch)?;
    let changes: Vec<_> = changes.iter().map(SettingChange::borrowed).collect();
    save_settings(
        &config,
        (&registry, ob_provider_all::PROVIDERS.vocabulary()),
        &changes,
    )?;

    let after = shown()?;
    let value = |key: &str| {
        after
            .settings
            .iter()
            .find(|setting| setting.key == key)
            .map(|setting| setting.value.clone())
    };
    assert_eq!(
        [
            "defaults.agent.pr-open",
            "defaults.agent.local-review",
            "defaults.loop.approve",
            "watch.automerge",
        ]
        .map(value),
        [
            Some(r#""ready""#),
            Some("false"),
            Some(r#""auto""#),
            Some("true")
        ]
        .map(|value| value.map(str::to_owned))
    );

    Ok(())
}
