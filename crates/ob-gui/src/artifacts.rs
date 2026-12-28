//! What the artifacts side shows: the list in scope, the artifact picked and its text.

use ob_gui_views::ViewKey;
use ob_proto::gui::{ArtifactRow, Artifacts};

/// A workspace and an artifact id, which is unique only within it.
type Id = (String, String);

#[derive(Debug, Default)]
pub(crate) struct Model {
    ws: Option<String>,
    all: bool,
    source: bool,
    listed: Option<ViewKey>,
    /// None until the list in scope is read.
    rows: Option<Result<Vec<ArtifactRow>, String>>,
    picked: Option<Id>,
    /// The artifact last asked for and the write time it had then.
    asked: Option<(Id, String)>,
    text: Option<(Id, String)>,
}

fn id_of(row: &ArtifactRow) -> Id {
    (row.ws.clone(), row.id.clone())
}

impl Model {
    pub(crate) fn list_key(&self) -> Option<ViewKey> {
        match (self.all, &self.ws) {
            (true, _) => Some(ViewKey::Artifacts(None)),
            (false, ws) => ws.clone().map(|ws| ViewKey::Artifacts(Some(ws))),
        }
    }

    /// The list to read, only when the workspace or scope asks for another one.
    pub(crate) fn focus(&mut self, ws: Option<&str>) -> Option<ViewKey> {
        self.ws = ws.map(str::to_owned);
        let wanted = self.list_key();
        if self.listed == wanted {
            return None;
        }
        self.listed.clone_from(&wanted);
        self.rows = None;
        wanted
    }

    /// The list to read again for a changed key.
    pub(crate) fn stale(&self, ws: Option<&str>) -> Option<ViewKey> {
        let listed = self.listed.clone()?;
        let ours = ws.is_none_or(|ws| listed == ViewKey::Artifacts(Some(ws.to_owned())));
        ours.then_some(listed)
    }

    /// True when what is shown may have changed.
    pub(crate) fn apply(&mut self, key: &ViewKey, body: Result<&str, String>) -> bool {
        let parsed = body.and_then(|text| {
            serde_json::from_str::<Artifacts>(text).map_err(|why| why.to_string())
        });
        match key {
            ViewKey::Artifacts(_) if self.listed.as_ref() == Some(key) => {
                self.rows = Some(parsed.map(|read| read.artifacts));
                let kept = self.row().is_some();
                if !kept {
                    self.picked = self.rows().first().map(id_of);
                }
                true
            }
            ViewKey::Artifact(ws, id) => {
                let asked = (ws.clone(), id.clone());
                if self.picked.as_ref() != Some(&asked) {
                    return false;
                }
                let text = parsed
                    .ok()
                    .and_then(|read| read.artifacts.into_iter().find_map(|row| row.text));
                if text.is_none() {
                    self.asked = None;
                }
                self.text = text.map(|text| (asked, text));
                true
            }
            ViewKey::Sidebar
            | ViewKey::Armadas
            | ViewKey::Apps
            | ViewKey::AppsUsage
            | ViewKey::Components
            | ViewKey::Agent(_)
            | ViewKey::Top(_)
            | ViewKey::Worklist
            | ViewKey::WorklistScope(_)
            | ViewKey::Bindings
            | ViewKey::Prs(_)
            | ViewKey::Stats
            | ViewKey::Perf(_)
            | ViewKey::Checks
            | ViewKey::Turns(_)
            | ViewKey::Requests
            | ViewKey::Proposals
            | ViewKey::Review
            | ViewKey::Held(_)
            | ViewKey::Diff(_)
            | ViewKey::DiffPanel(_)
            | ViewKey::CheckViews(_)
            | ViewKey::Procs
            | ViewKey::Thread
            | ViewKey::Automation(_)
            | ViewKey::Finished
            | ViewKey::FinishedSummary(_)
            | ViewKey::Tasks(_)
            | ViewKey::Inbox(_)
            | ViewKey::Artifacts(_)
            | ViewKey::Releases => false,
        }
    }

    /// The text to read, once for each write of the picked artifact.
    pub(crate) fn wanted_text(&mut self) -> Option<ViewKey> {
        let row = self.row()?;
        let wanted = (id_of(row), format!("{:?}", row.at));
        if self.asked.as_ref() == Some(&wanted) {
            return None;
        }
        let key = ViewKey::artifact(&row.ws, &row.id);
        self.asked = Some(wanted);
        key
    }

    pub(crate) fn rows(&self) -> &[ArtifactRow] {
        match &self.rows {
            Some(Ok(rows)) => rows,
            Some(Err(_)) | None => &[],
        }
    }

    pub(crate) fn failure(&self) -> Option<&str> {
        self.rows.as_ref()?.as_ref().err().map(String::as_str)
    }

    pub(crate) const fn loading(&self) -> bool {
        self.rows.is_none()
    }

    /// The artifacts of the workspace shown, whatever the scope lists.
    pub(crate) fn count(&self) -> usize {
        let own = |row: &&ArtifactRow| Some(&row.ws) == self.ws.as_ref();
        self.rows().iter().filter(own).count()
    }

    pub(crate) fn index(&self) -> usize {
        self.rows()
            .iter()
            .position(|row| Some(id_of(row)) == self.picked)
            .unwrap_or(0)
    }

    pub(crate) fn row(&self) -> Option<&ArtifactRow> {
        self.rows()
            .iter()
            .find(|row| Some(id_of(row)) == self.picked)
    }

    pub(crate) fn text(&self) -> Option<&str> {
        self.text
            .as_ref()
            .filter(|(id, _)| Some(id) == self.picked.as_ref())
            .map(|(_, text)| text.as_str())
    }

    pub(crate) fn pick(&mut self, index: usize) {
        if let Some(id) = self.rows().get(index).map(id_of) {
            self.picked = Some(id);
        }
    }

    pub(crate) const fn all(&self) -> bool {
        self.all
    }

    pub(crate) const fn set_all(&mut self, all: bool) {
        self.all = all;
    }

    pub(crate) const fn source(&self) -> bool {
        self.source
    }

    pub(crate) const fn set_source(&mut self, source: bool) {
        self.source = source;
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn list(rows: &[(&str, &str, u64)]) -> String {
        let rows: Vec<_> = rows
            .iter()
            .map(|(ws, id, at)| {
                serde_json::json!({"ws": ws, "id": id, "kind": "plan", "title": id, "source": "tmp", "at": at})
            })
            .collect();
        serde_json::json!({ "artifacts": rows }).to_string()
    }

    fn of(ws: &str) -> ViewKey {
        ViewKey::Artifacts(Some(ws.to_owned()))
    }

    #[test]
    fn each_workspace_and_scope_reads_its_own_list_once() {
        let mut model = Model::default();
        let reads = [Some("w1"), Some("w1"), Some("w2")].map(|ws| model.focus(ws));
        assert_eq!(reads, [Some(of("w1")), None, Some(of("w2"))]);

        model.set_all(true);
        assert_eq!(model.focus(Some("w2")), Some(ViewKey::Artifacts(None)));
    }

    #[test]
    fn a_read_keeps_the_picked_artifact_and_reads_its_text_once_per_write() {
        let mut model = Model::default();
        model.focus(Some("w1"));
        model.apply(&of("w1"), Ok(&list(&[("w1", "a", 1), ("w1", "b", 1)])));
        model.pick(1);
        let asked = [model.wanted_text(), model.wanted_text()];
        assert_eq!(asked, [ViewKey::artifact("w1", "b"), None]);

        model.apply(&of("w1"), Ok(&list(&[("w1", "new", 3), ("w1", "b", 2)])));
        assert_eq!(
            (model.index(), model.wanted_text()),
            (1, ViewKey::artifact("w1", "b"))
        );
    }

    #[test]
    fn a_text_or_list_that_is_not_the_one_shown_is_dropped() {
        let mut model = Model::default();
        model.focus(Some("w1"));
        model.apply(&of("w1"), Ok(&list(&[("w1", "a", 1)])));

        assert!(!model.apply(&of("w2"), Ok(&list(&[]))));
        let other = ViewKey::Artifact("w1".to_owned(), "z".to_owned());
        assert!(!model.apply(&other, Ok(&list(&[("w1", "z", 1)]))));
        assert_eq!((model.count(), model.text()), (1, None));
    }

    #[test]
    fn the_count_is_the_shown_workspaces_in_either_scope() {
        let mut model = Model::default();
        model.set_all(true);
        model.focus(Some("w1"));
        let rows = list(&[("w2", "a", 2), ("w1", "b", 1), ("@root", "c", 1)]);
        model.apply(&ViewKey::Artifacts(None), Ok(&rows));

        assert_eq!((model.rows().len(), model.count()), (3, 1));
    }

    #[test]
    fn a_change_rereads_only_a_list_it_touches() {
        let mut model = Model::default();
        model.focus(Some("w1"));

        let reads = [Some("w1"), Some("w2"), None].map(|ws| model.stale(ws));
        assert_eq!(reads, [Some(of("w1")), None, Some(of("w1"))]);
    }
}
