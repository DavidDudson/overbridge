//! The diff viewer of a review environment as an overlay over the pane, as `openDiffOverlay` of `src/panes.ts` opens it.

use ob_cli::Env;
use ob_mux::Mux;
use ob_mux::tmux::{Direction, NewPane};
use serde_json::Value;

fn terminal_dir(env: &Env, ws: &str) -> String {
    let first = std::fs::read_to_string(env.meta().join("state.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|state| {
            state
                .get("workspaces")?
                .get(ws)?
                .get("repos")?
                .as_object()?
                .keys()
                .next()
                .cloned()
        });

    first
        .map_or_else(|| env.root.join(ws), |repo| env.root.join(ws).join(repo))
        .to_string_lossy()
        .into_owned()
}

/// Open the viewer over this pane, else over the tab's agent pane: what it said when it could not.
pub(crate) fn open(env: &Env, own: &[String], mux: &dyn Mux, ws: &str) -> String {
    let agent = format!("{ws} \u{b7} claude");
    let anchor = mux.own_pane_id().map(str::to_owned).or_else(|| {
        mux.list_panes()
            .into_iter()
            .find(|pane| !pane.exited && pane.tab == ws && pane.title == agent)
            .map(|pane| pane.id)
    });
    let mut command = own.to_vec();

    command.extend(["diff", "viewer", "--ws", ws].map(str::to_owned));

    let opened = mux.new_pane(&NewPane {
        anchor: anchor.unwrap_or_default(),
        direction: Direction::Right,
        title: format!("{ws} \u{b7} diff (viewer)"),
        cwd: terminal_dir(env, ws),
        command,
        floating: true,
        size: None,
    });

    if opened {
        String::new()
    } else {
        "could not open the diff viewer".to_owned()
    }
}
