//! `GET /view/checkout/<repo>`: the repo's @explore checkout and how its last sync went.

use ob_proto::gui::RepoCheckout;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub repo: String,
    pub dir: String,
    #[serde(default)]
    pub synced: Option<Synced>,
    /// The name of the repo's `ide` config.
    #[serde(default)]
    pub ide: Option<String>,
}

/// One ended `overbridge explore sync`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Synced {
    pub at: u64,
    pub ok: bool,
    pub stderr: String,
}

/// What the sync said about leaving the checkout, or why it failed, on one line. A sync that worked may print
/// progress, which is not a note.
fn note(repo: &str, synced: &Synced) -> Option<String> {
    // the sync's notes start with the repo's name, its failure with the program's
    let kept = [format!("{repo} has "), format!("{repo}: ")];
    let said = synced
        .stderr
        .lines()
        .skip_while(|line| {
            if synced.ok {
                !kept.iter().any(|start| line.starts_with(start))
            } else {
                !line.starts_with("overbridge: ")
            }
        })
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ");
    let said: String = said
        .strip_prefix("overbridge: ")
        .unwrap_or(&said)
        .chars()
        .filter(|item| !item.is_control())
        .collect();

    match (said.is_empty(), synced.ok) {
        (false, _) => Some(said),
        (true, true) => None,
        (true, false) => Some("The sync failed".to_owned()),
    }
}

#[must_use]
pub fn checkout(input: Input) -> RepoCheckout {
    RepoCheckout {
        checked_at: input.synced.as_ref().map(|synced| synced.at),
        note: input
            .synced
            .as_ref()
            .and_then(|synced| note(&input.repo, synced)),
        editor: input
            .ide
            .filter(|name| name != "none")
            .map(|name| match name.as_str() {
                "vscode" => "code".to_owned(),
                _ => name,
            }),
        repo: input.repo,
        dir: input.dir,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Input, Synced, checkout, note};

    #[rstest]
    #[case::vs_code("vscode", Some("code"))]
    #[case::other("zed", Some("zed"))]
    #[case::none("none", None)]
    fn the_editor_is_the_command_of_the_configured_ide(
        #[case] ide: &str,
        #[case] want: Option<&str>,
    ) {
        let input = Input {
            repo: "web".to_owned(),
            dir: String::new(),
            synced: None,
            ide: Some(ide.to_owned()),
        };

        assert_eq!(checkout(input).editor.as_deref(), want);
    }

    #[rstest]
    #[case::moved(true, "", None)]
    #[case::cloned(true, "Cloning into bare repository 'web.git'...\n", None)]
    #[case::dirty(
        true,
        "web has local changes. Left it where it is\n",
        Some("web has local changes. Left it where it is")
    )]
    #[case::blocked_move(
        true,
        "web: could not move to origin/main: error: would overwrite\n\t.env\n",
        Some("web: could not move to origin/main: error: would overwrite .env")
    )]
    #[case::failed(
        false,
        "noise\noverbridge: git fetch failed:\nfatal: no route\n",
        Some("git fetch failed: fatal: no route")
    )]
    #[case::failed_silently(false, "", Some("The sync failed"))]
    fn a_sync_says_why_the_checkout_did_not_move(
        #[case] ok: bool,
        #[case] stderr: &str,
        #[case] want: Option<&str>,
    ) {
        let synced = Synced {
            at: 1,
            ok,
            stderr: stderr.to_owned(),
        };

        assert_eq!(note("web", &synced).as_deref(), want);
    }
}
