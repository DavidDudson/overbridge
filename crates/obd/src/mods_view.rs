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

/// None when the root config does not load: the screen's own read says why.
pub(crate) fn rows(root: &Path, meta: &Path, chats: &[String]) -> Vec<ModRow> {
    let Ok(layers) = ob_config::load_root_layers(&root.join(ob_config::ROOT_CONFIG_FILE)) else {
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

    use super::pending;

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
