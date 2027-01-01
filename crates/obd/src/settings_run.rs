//! The Settings screen's read and save.
//!
//! Only `overbridge` links every config section, so both ask a child that writes nothing. obd writes the app file
//! itself, and rewrites `repos.toml` for a drop, for a request that passed the human gate: no command saves it.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use ob_config::{ROOT_CONFIG_FILE, Registry, SettingChange, save_settings};
use serde_json::Value;

use crate::action_run::{Ran, Runner, Scene};
use crate::files::meta_dir;
use crate::registered;

const ROOT_ENV: &str = "OVERBRIDGE_ROOT";
const READ_LIMIT: Duration = Duration::from_secs(30);

/// `GET /view/settings`.
pub(crate) fn view(program: &OsStr, root: &Path, chats: &[String]) -> Result<Value, String> {
    let mut command = Command::new(program);
    command
        .args(["config", "settings"])
        .env(ROOT_ENV, root)
        .current_dir(root);
    let done = ob_spawn::capture(&mut command, READ_LIMIT).map_err(|why| why.to_string())?;

    if !done.success {
        return Err(done.stderr.trim().to_owned());
    }

    let read: ob_view::settings_view::Input =
        serde_json::from_str(&done.stdout).map_err(|why| why.to_string())?;
    let repos = registered::input(root, &meta_dir(root))?;
    let input = ob_view::settings_view::Input {
        file: read.file,
        settings: read.settings,
        repos: read.repos,
        mods: crate::mods_view::rows(root, &meta_dir(root), chats),
        ..repos
    };

    serde_json::to_value(ob_view::settings_view::settings(input)).map_err(|why| why.to_string())
}

/// The change key that drops a repo: `repo` names it and `value` lists the workspaces the person was told hold it.
const REGISTERED: &str = "registered";

/// A batch as it is carried out: what goes to the app file, and the repos to drop.
struct Batch {
    settings: Vec<SettingChange>,
    drops: BTreeMap<String, Vec<String>>,
}

fn batch(changes: &str) -> Result<Batch, String> {
    let changes: Vec<SettingChange> =
        serde_json::from_str(changes).map_err(|why| why.to_string())?;
    let (drops, settings): (Vec<_>, Vec<_>) = changes
        .into_iter()
        .partition(|change| change.key == REGISTERED);
    let drops = drops
        .into_iter()
        .map(|change| {
            let told = change
                .value
                .and_then(|value| serde_json::from_value(value).ok());

            change
                .repo
                .zip(told)
                .ok_or_else(|| "a drop names its repo and its workspaces".to_owned())
        })
        .collect::<Result<_, _>>()?;

    Ok(Batch { settings, drops })
}

/// Checks all of the batch, the app file's half with a child, then writes all of it.
fn save(root: &Path, batch: &Batch, check: impl FnOnce(&str) -> Ran) -> Result<(), String> {
    let meta = meta_dir(root);

    if !batch.drops.is_empty() {
        registered::dropped(root, &meta, &batch.drops)?;
    }

    if !batch.settings.is_empty() {
        let text = serde_json::to_string(&batch.settings).map_err(|why| why.to_string())?;
        let checked = check(&text);

        if !checked.ok {
            return Err(Some(checked.error)
                .filter(|why| !why.is_empty())
                .unwrap_or_else(|| "the settings check failed".to_owned()));
        }
        let changes: Vec<_> = batch.settings.iter().map(SettingChange::borrowed).collect();

        // The child checked what the sections say.
        save_settings(
            &root.join(ROOT_CONFIG_FILE),
            (
                &Registry::default(),
                crate::providers::PROVIDERS.vocabulary(),
            ),
            &changes,
        )
        .map_err(|why| why.to_string())?;
    }

    if batch.drops.is_empty() {
        return Ok(());
    }
    registered::write(root, &meta, &batch.drops)
}

/// Carries out `settings-save`: the whole batch is checked, before any of it is written.
#[must_use]
pub fn with_settings_saves(root: std::path::PathBuf, inner: Runner) -> Runner {
    Arc::new(move |words, scene| {
        let [name, changes] = words else {
            return inner(words, scene);
        };
        if name != ob_action::Action::SettingsSave.name() {
            return inner(words, scene);
        }

        let own = Scene {
            cwd: Some(root.clone()),
            env: vec![(ROOT_ENV.to_owned(), root.display().to_string())],
        };
        let check = |changes: &str| {
            inner(
                &["config", "settings", "--check", changes].map(str::to_owned),
                &own,
            )
        };
        let error = batch(changes)
            .and_then(|batch| save(&root, &batch, check))
            .err()
            .unwrap_or_default();

        Ran {
            ok: error.is_empty(),
            output: String::new(),
            error,
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[rstest::rstest]
    #[case::passes(true, Some(r#"{"max-workspaces":4}"#))]
    #[case::refused(false, None)]
    fn a_save_writes_only_what_the_check_passed(#[case] passes: bool, #[case] want: Option<&str>) {
        let root = tempfile::tempdir().expect("tempdir");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&seen);
        let child: Runner = Arc::new(move |words, _| {
            kept.lock().expect("lock").push(words.join(" "));
            Ran {
                ok: passes,
                output: String::new(),
                error: String::new(),
            }
        });
        let changes = r#"[{"key":"max-workspaces","value":4}]"#;
        let words = ["settings-save", changes].map(str::to_owned);

        let ran = with_settings_saves(root.path().to_owned(), child)(&words, &Scene::default());

        let saved = std::fs::read_to_string(root.path().join("app-settings.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|value| value.to_string());
        assert_eq!((ran.ok, saved.as_deref()), (passes, want));
        assert_eq!(
            *seen.lock().expect("lock"),
            [format!("config settings --check {changes}")]
        );
    }
}
