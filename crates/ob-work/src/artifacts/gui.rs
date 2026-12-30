//! What obd reads of the artifacts: the views' input, and the folders to watch.

use std::path::{Path, PathBuf};

use ob_proto::gui::ArtifactKind;
use ob_view::artifacts::{Found, Input};

use super::scan::{self, Artifact, Dirs, Kind, ORCHESTRATOR};
use super::{Host, name_ok};

/// What `/view/artifacts[/<ws>[/<id>]]` asks for.
#[derive(Debug, Clone, Copy)]
pub enum Wanted<'a> {
    All,
    Workspace(&'a str),
    /// One artifact of a workspace, with its text.
    One(&'a str, &'a str),
}

impl<'a> Wanted<'a> {
    const fn workspace(self) -> Option<&'a str> {
        match self {
            Self::All => None,
            Self::Workspace(ws) | Self::One(ws, _) => Some(ws),
        }
    }
}

fn dirs(root: &Path, now_ms: f64) -> Dirs<'_> {
    Dirs {
        root,
        claude: Host::from_process().claude,
        now_ms,
    }
}

/// The artifacts `artifacts ls` lists; none for a name no workspace can have, or an id it lacks.
#[must_use]
pub fn gui_artifacts(root: &Path, wanted: Wanted<'_>, now_ms: f64) -> Option<Input> {
    let place = wanted.workspace();
    if place.is_some_and(|ws| ws != ORCHESTRATOR && !name_ok(ws)) {
        return None;
    }
    let dirs = dirs(root, now_ms);
    let listed = scan::scan_artifacts(&dirs, place);
    let artifacts = match wanted {
        Wanted::One(_, id) => {
            let one = listed.iter().find(|artifact| artifact.id == id)?;
            // the window draws the places itself, so its text leaves them out
            let text = one
                .body
                .clone()
                .unwrap_or_else(|| scan::artifact_text(&dirs, one));
            vec![found(one, Some(text))]
        }
        Wanted::All | Wanted::Workspace(_) => listed
            .iter()
            .map(|artifact| found(artifact, None))
            .collect(),
    };

    Some(Input { artifacts })
}

/// Every folder the scan of every workspace reads, with the workspace it belongs to. A folder
/// need not exist yet.
#[must_use]
pub fn artifact_folders(root: &Path) -> Vec<(String, PathBuf)> {
    let dirs = dirs(root, 0.0);

    dirs.workspaces()
        .into_iter()
        .flat_map(|ws| {
            dirs.folders(&ws)
                .into_iter()
                .map(move |dir| (ws.clone(), dir))
        })
        .collect()
}

/// The folder trees that hold what [`artifact_folders`] names: the workspaces root, the meta dir
/// included, and the Claude projects folder.
#[must_use]
pub fn artifact_roots(root: &Path) -> Vec<PathBuf> {
    let projects = dirs(root, 0.0).claude.map(|base| base.join("projects"));

    std::iter::once(root.to_path_buf())
        .chain(projects)
        .collect()
}

fn found(artifact: &Artifact, text: Option<String>) -> Found {
    Found {
        id: artifact.id.clone(),
        ws: artifact.ws.clone(),
        kind: kind(artifact.kind),
        title: artifact.title.clone(),
        source: artifact.source.to_owned(),
        path: artifact
            .path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned()),
        at: artifact.at,
        problems: artifact.problems.clone(),
        text,
        url: artifact.url.clone(),
    }
}

pub(super) const fn kind(kind: Kind) -> ArtifactKind {
    match kind {
        Kind::Plan => ArtifactKind::Plan,
        Kind::TestPlan => ArtifactKind::TestPlan,
        Kind::Handoff => ArtifactKind::Handoff,
        Kind::Review => ArtifactKind::Review,
        Kind::PrBody => ArtifactKind::PrBody,
        Kind::Check => ArtifactKind::Check,
        Kind::Scratch => ArtifactKind::Scratch,
        Kind::Evidence => ArtifactKind::Evidence,
        Kind::Design => ArtifactKind::Design,
        Kind::Link => ArtifactKind::Link,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn root_with_a_plan() -> std::io::Result<tempfile::TempDir> {
        let root = tempfile::tempdir()?;
        let meta = root.path().join(".overbridge");
        let registered = meta.join("artifacts").join("w1");
        fs::create_dir_all(&registered)?;
        fs::write(meta.join("state.json"), r#"{"workspaces":{"w1":{}}}"#)?;
        fs::write(registered.join("1~plan-a.md"), "# A plan")?;
        fs::write(root.path().join("secret.md"), "not an artifact")?;

        Ok(root)
    }

    fn listed(root: &Path) -> Vec<Found> {
        gui_artifacts(root, Wanted::Workspace("w1"), 0.0)
            .map_or_else(Vec::new, |input| input.artifacts)
    }

    #[test]
    fn every_folder_the_scan_reads_is_under_a_watched_root() -> std::io::Result<()> {
        let root = root_with_a_plan()?;
        let roots = artifact_roots(root.path());

        let outside: Vec<_> = artifact_folders(root.path())
            .into_iter()
            .filter(|(_, dir)| !roots.iter().any(|top| dir.starts_with(top)))
            .collect();

        assert_eq!(outside, Vec::new());

        Ok(())
    }

    #[test]
    fn the_text_comes_only_with_the_view_of_one_artifact() -> std::io::Result<()> {
        let root = root_with_a_plan()?;
        let rows = listed(root.path());
        let titles: Vec<_> = rows
            .iter()
            .map(|one| (one.title.as_str(), one.text.as_deref()))
            .collect();
        assert_eq!(titles, [("A plan", None)]);

        let id = rows.first().map_or("", |one| one.id.as_str());
        let one = gui_artifacts(root.path(), Wanted::One("w1", id), 0.0)
            .and_then(|mut input| input.artifacts.pop())
            .and_then(|one| one.text);
        assert_eq!(one.as_deref(), Some("# A plan"));

        Ok(())
    }

    #[test]
    fn a_listed_check_carries_its_places() -> std::io::Result<()> {
        let root = root_with_a_plan()?;
        let meta = root.path().join(".overbridge");
        fs::create_dir_all(meta.join("history"))?;
        fs::write(
            meta.join("history/w1.jsonl"),
            r#"{"kind":"check","at":1000,"repo":"r","command":"tsc","exit":2}"#,
        )?;
        fs::create_dir_all(meta.join("check-output/w1"))?;
        fs::write(
            meta.join("check-output/w1/1000.json"),
            r#"{"at":1000,"repo":"r","problems":[{"path":"a.ts","line":3,"message":"bad"}],"lines":[]}"#,
        )?;

        let paths: Vec<_> = listed(root.path())
            .into_iter()
            .flat_map(|one| one.problems)
            .map(|problem| problem.path)
            .collect();
        assert_eq!(paths, ["a.ts"]);

        Ok(())
    }

    #[test]
    fn a_link_is_listed_once_and_a_pasted_one_wins() -> std::io::Result<()> {
        let root = root_with_a_plan()?;
        let registered = root.path().join(".overbridge/artifacts/w1");
        fs::write(
            registered.join("2~link-a.md"),
            "# Pricing\n\nhttps://claude.ai/artifact/abcdefgh\n",
        )?;
        fs::write(
            registered.join("3~plan-b.md"),
            "# B\nhttps://claude.ai/artifact/abcdefgh https://claude.ai/artifact/12345678",
        )?;

        let links: Vec<_> = listed(root.path())
            .into_iter()
            .filter(|one| one.url.is_some())
            .map(|one| (one.title, one.source))
            .collect();
        let mut sorted = links;
        sorted.sort();
        assert_eq!(
            sorted,
            [
                (
                    "Claude artifact 12345678".to_owned(),
                    "registered".to_owned()
                ),
                ("Pricing".to_owned(), "pasted".to_owned()),
            ]
        );

        Ok(())
    }

    #[test]
    fn nothing_outside_the_scan_can_be_read() -> std::io::Result<()> {
        let root = root_with_a_plan()?;
        let outside = root.path().join("secret.md").to_string_lossy().into_owned();

        for wanted in [
            Wanted::One("w1", &outside),
            Wanted::One("w1", "../../secret"),
            Wanted::Workspace("../.."),
        ] {
            assert!(
                gui_artifacts(root.path(), wanted, 0.0).is_none(),
                "{wanted:?}"
            );
        }

        Ok(())
    }
}
