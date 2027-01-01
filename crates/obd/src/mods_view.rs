//! The Settings screen's Mods rows: what a workspace can load, and which running agents still wait for the choice.

use std::path::Path;

use ob_fs::liveness::pid_alive;
use ob_fs::read_json;
use ob_proto::gui::ModRow;
use ob_proto::state::State;

use crate::watch_host::agent_up;

/// A running workspace and what its agent's launch left off.
type Running = (String, Vec<String>);

fn pending(name: &str, off: bool, running: &[Running]) -> Vec<String> {
    running
        .iter()
        .filter(|(_, launched)| launched.iter().any(|mod_name| mod_name == name) != off)
        .map(|(ws, _)| ws.clone())
        .collect()
}

fn running(root: &Path, meta: &Path, chats: &[String]) -> Vec<Running> {
    read_json::<State>(&meta.join("state.json"))
        .ok()
        .flatten()
        .map_or_default(|state| state.workspaces)
        .iter()
        .filter(|(ws, _)| chats.contains(*ws) || agent_up(meta, ws, &|pid| pid_alive(pid)))
        .map(|(ws, _)| (ws.clone(), ob_ws::launched_off(&root.join(ws))))
        .collect()
}

/// Keep what the agent just started in `ws` leaves off. A spec that is only read starts nothing, so only a start calls this.
pub(crate) fn record_start(root: &Path, ws: &str) {
    let folder = root.join(ws);
    if !folder.is_dir() {
        return;
    }
    let off = ob_config::load_root_layers(
        &root.join(ob_config::ROOT_CONFIG_FILE),
        crate::providers::PROVIDERS.vocabulary(),
    )
    .map_or_default(|layers| ob_ws::mods_off(layers.to_json()));

    if let Err(err) = ob_ws::record_launched_off(&folder, &off) {
        tracing::warn!(workspace = %ws, error = %err, "could not record which mods the agent started without");
    }
}

/// None when the root config does not load: the screen's own read says why.
pub(crate) fn rows(root: &Path, meta: &Path, chats: &[String]) -> Vec<ModRow> {
    let Ok(layers) = ob_config::load_root_layers(
        &root.join(ob_config::ROOT_CONFIG_FILE),
        crate::providers::PROVIDERS.vocabulary(),
    ) else {
        return Vec::new();
    };
    let config = layers.to_json();
    let var = |name: &str| std::env::var(name).ok();
    let home = var("HOME").unwrap_or_default();
    let dir = ob_ws::mods_dir(
        config.get("modsDir").and_then(serde_json::Value::as_str),
        Path::new(&home),
        var("CLAUDE_CONFIG_DIR").as_deref(),
        root,
    );
    let bundled = config
        .get("bundledMods")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    let package = bundled
        .then(|| ob_env::package_dir(&var, std::env::current_exe().ok().as_deref()))
        .flatten();
    let off = ob_ws::mods_off(config);
    let running = running(root, meta, chats);

    ob_ws::mod_names(&dir, package.as_deref())
        .into_iter()
        .map(|found| ModRow {
            pending: pending(&found.name, off.contains(&found.name), &running),
            name: found.name,
            bundled: found.bundled,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{pending, record_start};

    #[test]
    fn a_start_records_the_mods_it_leaves_off() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        std::fs::create_dir_all(root.path().join("w1"))?;
        std::fs::write(root.path().join("config.yml"), "mods-off: [compact-work]\n")?;

        record_start(root.path(), "w1");

        assert_eq!(
            ob_ws::launched_off(&root.path().join("w1")),
            ["compact-work"]
        );

        Ok(())
    }

    #[rstest]
    #[case::switched_off_since(true, &["w1"])]
    #[case::switched_on_since(false, &["w2"])]
    fn an_agent_is_pending_until_its_launch_matches_the_choice(
        #[case] off: bool,
        #[case] want: &[&str],
    ) {
        let running = [
            ("w1".to_owned(), Vec::new()),
            ("w2".to_owned(), vec!["panel".to_owned()]),
        ];

        assert_eq!(pending("panel", off, &running), want);
    }
}
