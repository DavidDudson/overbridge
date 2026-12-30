//! The Settings screen's read and save.
//!
//! Only `overbridge` links every config section, so both ask a child that writes nothing. obd writes the app file
//! itself, for a request that passed the human gate: no command saves it.

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use ob_config::{ROOT_CONFIG_FILE, Registry, SettingChange, save_settings};
use serde_json::Value;

use crate::action_run::{Ran, Runner, Scene};

const ROOT_ENV: &str = "OVERBRIDGE_ROOT";
const READ_LIMIT: Duration = Duration::from_secs(30);

/// `GET /view/settings`.
pub(crate) fn view(program: &OsStr, root: &Path) -> Result<Value, String> {
    let mut command = Command::new(program);
    command
        .args(["config", "settings"])
        .env(ROOT_ENV, root)
        .current_dir(root);
    let done = ob_spawn::capture(&mut command, READ_LIMIT).map_err(|why| why.to_string())?;

    if !done.success {
        return Err(done.stderr.trim().to_owned());
    }

    let input: ob_view::settings_view::Input =
        serde_json::from_str(&done.stdout).map_err(|why| why.to_string())?;

    serde_json::to_value(ob_view::settings_view::settings(input)).map_err(|why| why.to_string())
}

fn save(root: &Path, changes: &str) -> Result<(), String> {
    let changes: Vec<SettingChange> =
        serde_json::from_str(changes).map_err(|why| why.to_string())?;
    let changes: Vec<_> = changes.iter().map(SettingChange::borrowed).collect();

    // The child checked what the sections say.
    save_settings(&root.join(ROOT_CONFIG_FILE), &Registry::default(), &changes)
        .map_err(|why| why.to_string())
}

/// Carries out `settings-save`: `inner` checks the batch with a child, then all of it is written or none.
#[must_use]
pub fn with_settings_saves(root: std::path::PathBuf, inner: Runner) -> Runner {
    Arc::new(move |words, scene| {
        let [name, changes] = words else {
            return inner(words, scene);
        };
        if name != ob_action::Action::SettingsSave.name() {
            return inner(words, scene);
        }

        let check = ["config", "settings", "--check", changes].map(str::to_owned);
        let own = Scene {
            cwd: Some(root.clone()),
            env: vec![(ROOT_ENV.to_owned(), root.display().to_string())],
        };
        let checked = inner(&check, &own);
        if !checked.ok {
            return checked;
        }
        let error = save(&root, changes).err().unwrap_or_default();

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
