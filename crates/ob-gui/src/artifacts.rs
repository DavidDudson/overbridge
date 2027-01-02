//! What the artifacts side shows: the list in scope, the artifact picked and its text.

use std::collections::{BTreeMap, BTreeSet};

use ob_gui_views::ViewKey;
use ob_proto::gui::{
    ArtifactCategory, ArtifactKind, ArtifactLine, ArtifactRow, Artifacts, Figure, artifact_lines,
};

/// A workspace and an artifact id, which is unique only within it.
type Id = (String, String);

#[derive(Debug, Default)]
pub(crate) struct Model {
    ws: Option<String>,
    all: bool,
    as_source: bool,
    listed: Option<ViewKey>,
    /// None until the list in scope is read.
    rows: Option<Result<Vec<ArtifactRow>, String>>,
    picked: Option<Id>,
    /// The workspaces with a waiting plan.
    plans_waiting: BTreeSet<String>,
    /// The plan last picked for its wait, so one is picked once while its workspace stays shown.
    plan_picked: Option<Id>,
    /// The artifact the user last picked, which a newer plan never replaces.
    chosen: Option<Id>,
    /// The Plan side shows: only the plans of the workspace shown are listed.
    plans_only: bool,
    /// The categories turned from how they start.
    flipped: BTreeSet<ArtifactCategory>,
    /// The artifact last asked for and the write time it had then.
    asked: Option<(Id, String)>,
    /// None text is a read that failed, tried again after the next list read.
    text: Option<(Id, Option<String>)>,
    /// The write time each listed file last had, kept across lists.
    written: BTreeMap<String, Figure>,
    /// Files written again since they were last listed, whose drawn pictures are stale.
    rewritten: Vec<String>,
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
        if self.ws.as_deref() != ws {
            self.plan_picked = None;
        }
        self.ws = ws.map(str::to_owned);
        self.repick();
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

    fn note_written(&mut self, rows: &[ArtifactRow]) {
        for row in rows {
            let Some(path) = &row.path else { continue };
            let before = self.written.insert(path.clone(), row.at);
            if before.is_some_and(|at| at != row.at) {
                self.rewritten.push(path.clone());
            }
        }
    }

    pub(crate) fn take_rewritten(&mut self) -> Vec<String> {
        std::mem::take(&mut self.rewritten)
    }

    /// True when what is shown may have changed.
    pub(crate) fn apply(&mut self, key: &ViewKey, body: Result<&str, String>) -> bool {
        let parsed = body.and_then(|text| {
            serde_json::from_str::<Artifacts>(text).map_err(|why| why.to_string())
        });
        match key {
            ViewKey::Artifacts(_) if self.listed.as_ref() == Some(key) => {
                let rows = parsed.map(|read| read.artifacts);
                let retry = self.failed_text();
                if retry {
                    self.asked = None;
                    self.text = None;
                }
                if !retry && self.rows.as_ref() == Some(&rows) {
                    return false;
                }
                self.note_written(rows.as_deref().unwrap_or_default());
                self.rows = Some(rows);
                let kept = self.row().is_some_and(|row| self.lists(row));
                if !kept {
                    self.picked = self.first();
                }
                true
            }
            ViewKey::Artifact(ws, id) => {
                let asked = (ws.clone(), id.clone());
                if self.picked.as_ref() != Some(&asked) {
                    self.asked = None;
                    return false;
                }
                let text = parsed
                    .ok()
                    .and_then(|read| read.artifacts.into_iter().find_map(|row| row.text));
                self.text = Some((asked, text));
                true
            }
            ViewKey::Sidebar
            | ViewKey::Armadas
            | ViewKey::Milestones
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
            | ViewKey::Chat(_)
            | ViewKey::Automation(_)
            | ViewKey::Finished
            | ViewKey::FinishedSummary(_)
            | ViewKey::FinishedTurns(_)
            | ViewKey::FinishedTurn(..)
            | ViewKey::FinishedDiff(_)
            | ViewKey::ArmadaSummary(_)
            | ViewKey::Tasks(_)
            | ViewKey::Inbox(_)
            | ViewKey::Feedback(_)
            | ViewKey::WsChecks(_)
            | ViewKey::Checkout(_)
            | ViewKey::Artifacts(_)
            | ViewKey::Releases
            | ViewKey::Settings
            | ViewKey::Repos
            | ViewKey::Departures
            | ViewKey::Labels => false,
        }
    }

    /// The text to read, once for each write of the picked artifact.
    pub(crate) fn wanted_text(&mut self) -> Option<ViewKey> {
        // a link has no text to read
        let row = self.row().filter(|row| row.url.is_none())?;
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
    pub(crate) fn own(&self) -> impl Iterator<Item = &ArtifactRow> {
        let own = |row: &&ArtifactRow| Some(&row.ws) == self.ws.as_ref();
        self.rows().iter().filter(own)
    }

    /// The rows of `rows` under their category heads.
    pub(crate) fn lines<'a>(
        &self,
        rows: impl Iterator<Item = &'a ArtifactRow>,
    ) -> Vec<ArtifactLine> {
        let kinds: Vec<_> = rows.map(|row| &row.kind).collect();
        artifact_lines(&kinds, &self.flipped)
    }

    pub(crate) fn fold(&mut self, category: ArtifactCategory) {
        if !self.flipped.remove(&category) {
            self.flipped.insert(category);
        }
    }

    /// The first artifact of an open category, else the newest.
    fn first(&self) -> Option<Id> {
        if self.plans_only {
            return self.current_plan();
        }
        let open = self.lines(self.rows().iter());
        let listed = open.into_iter().find_map(|line| match line {
            ArtifactLine::Row(index) => self.rows().get(index),
            ArtifactLine::Head { .. } => None,
        });

        listed.or_else(|| self.rows().first()).map(id_of)
    }

    pub(crate) fn set_plans_waiting(&mut self, waiting: BTreeSet<String>) {
        self.plans_waiting = waiting;
    }

    fn lists(&self, row: &ArtifactRow) -> bool {
        !self.plans_only || (Some(&row.ws) == self.ws.as_ref() && row.kind == ArtifactKind::Plan)
    }

    /// The artifacts the side on screen lists.
    pub(crate) fn listed(&self) -> impl Iterator<Item = &ArtifactRow> {
        self.rows().iter().filter(|row| self.lists(row))
    }

    pub(crate) const fn plans_only(&self) -> bool {
        self.plans_only
    }

    pub(crate) fn set_plans_only(&mut self, plans_only: bool) {
        if self.plans_only != plans_only {
            self.plans_only = plans_only;
            if plans_only {
                self.pick_current_plan();
            } else {
                self.repick();
            }
        }
    }

    /// Picks the plan that asks for an answer, whatever was read last.
    pub(crate) fn pick_current_plan(&mut self) {
        if self.rows.is_some() {
            self.picked = self.current_plan();
        }
    }

    /// Moves an automatic pick on the Plan side to the current plan. A plan that waits stays on screen, so an answer
    /// never lands on a plan not read.
    pub(crate) fn follow_plans(&mut self) {
        let held = self.picked == self.chosen
            || self.row().is_some_and(|row| {
                row.source == "plan mode" && self.plans_waiting.contains(&row.ws)
            });
        if self.plans_only && !held {
            self.pick_current_plan();
        }
    }

    /// Replaces a pick the side does not list.
    fn repick(&mut self) {
        if self.rows.is_some() && !self.row().is_some_and(|row| self.lists(row)) {
            self.picked = self.first();
        }
    }

    /// The waiting plan, else the newest one, a plan-mode document winning a tie.
    fn current_plan(&self) -> Option<Id> {
        let of_plan_mode = |row: &ArtifactRow| row.source == "plan mode";

        self.waiting_plan().or_else(|| {
            self.listed()
                .max_by(|one, other| {
                    one.at
                        .get()
                        .total_cmp(&other.at.get())
                        .then(of_plan_mode(one).cmp(&of_plan_mode(other)))
                })
                .map(id_of)
        })
    }

    /// Picks the waiting plan of the workspace shown, once.
    pub(crate) fn pick_waiting_plan(&mut self) {
        let found = self
            .waiting_plan()
            .filter(|plan| self.plan_picked.as_ref() != Some(plan));
        if let Some(plan) = found {
            self.picked = Some(plan.clone());
            self.plan_picked = Some(plan);
        }
    }

    /// The newest plan-mode document of the workspace shown, while its plan waits.
    fn waiting_plan(&self) -> Option<Id> {
        let ws = self
            .ws
            .as_ref()
            .filter(|ws| self.plans_waiting.contains(*ws))?;

        self.rows()
            .iter()
            .filter(|row| {
                &row.ws == ws && row.kind == ArtifactKind::Plan && row.source == "plan mode"
            })
            .max_by(|one, other| one.at.get().total_cmp(&other.at.get()))
            .map(id_of)
    }

    /// Picks an artifact of the workspace shown.
    pub(crate) fn pick_own(&mut self, id: &str) {
        let found = self.own().find(|row| row.id == id).map(id_of);
        if found.is_some() {
            self.chosen.clone_from(&found);
            self.picked = found;
        }
    }

    pub(crate) fn position(&self, ws: &str, id: &str) -> Option<usize> {
        self.rows()
            .iter()
            .position(|row| row.ws == ws && row.id == id)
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
            .and_then(|(_, text)| text.as_deref())
    }

    /// True when the picked artifact's text could not be read.
    pub(crate) fn failed_text(&self) -> bool {
        self.text
            .as_ref()
            .is_some_and(|(id, text)| Some(id) == self.picked.as_ref() && text.is_none())
    }

    pub(crate) fn pick(&mut self, index: usize) {
        if let Some(id) = self.rows().get(index).map(id_of) {
            self.chosen = Some(id.clone());
            self.picked = Some(id);
        }
    }

    pub(crate) const fn all(&self) -> bool {
        self.all
    }

    pub(crate) const fn set_all(&mut self, all: bool) {
        self.all = all;
    }

    pub(crate) const fn as_source(&self) -> bool {
        self.as_source
    }

    pub(crate) const fn set_as_source(&mut self, as_source: bool) {
        self.as_source = as_source;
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
        let read = model.wanted_text();
        assert_eq!(
            (model.row().map(|row| row.id.as_str()), read),
            (Some("b"), ViewKey::artifact("w1", "b"))
        );
    }

    fn plans(rows: &[(&str, &str, u64)]) -> String {
        list(rows).replace("\"tmp\"", "\"plan mode\"")
    }

    #[test]
    fn the_plan_side_lists_the_workspaces_plans_and_picks_the_current_one() {
        let mut model = Model::default();
        model.set_all(true);
        model.focus(Some("w1"));
        let rows = list(&[("w1", "note", 9), ("w2", "other", 8), ("w1", "doc", 1)]);
        let rows = rows.replacen(
            "\"kind\":\"plan\",\"title\":\"note\"",
            "\"kind\":\"check\",\"title\":\"note\"",
            1,
        );
        model.apply(&ViewKey::Artifacts(None), Ok(&rows));

        model.set_plans_only(true);
        let shown: Vec<&str> = model.listed().map(|row| row.id.as_str()).collect();

        assert_eq!(
            (shown, model.row().map(|row| row.id.as_str())),
            (vec!["doc"], Some("doc"))
        );
    }

    #[test]
    fn with_nothing_waiting_a_newer_plan_beats_an_older_plan_mode_document() {
        let mut model = Model::default();
        model.focus(Some("w1"));
        let rows =
            list(&[("w1", "old", 1), ("w1", "new", 2)]).replacen("\"tmp\"", "\"plan mode\"", 1);
        model.apply(&of("w1"), Ok(&rows));

        model.set_plans_only(true);

        assert_eq!(model.row().map(|row| row.id.as_str()), Some("new"));
    }

    #[test]
    fn a_newer_plan_replaces_an_automatic_pick_and_never_the_users() {
        let mut model = Model::default();
        model.focus(Some("w1"));
        model.apply(&of("w1"), Ok(&list(&[("w1", "a", 1)])));
        model.set_plans_only(true);
        let newer = list(&[("w1", "a", 1), ("w1", "b", 2)]);
        model.apply(&of("w1"), Ok(&newer));
        model.follow_plans();
        let followed = model.row().map(|row| row.id.clone());

        model.pick(0);
        model.apply(
            &of("w1"),
            Ok(&list(&[("w1", "a", 1), ("w1", "b", 2), ("w1", "c", 3)])),
        );
        model.follow_plans();

        assert_eq!(
            (followed.as_deref(), model.row().map(|row| row.id.as_str())),
            (Some("b"), Some("a"))
        );
    }

    #[test]
    fn showing_the_plan_side_leaves_an_older_pick_for_the_waiting_plan() {
        let mut model = Model::default();
        model.focus(Some("w1"));
        model.set_plans_waiting(BTreeSet::from(["w1".to_owned()]));
        model.apply(&of("w1"), Ok(&plans(&[("w1", "old", 1), ("w1", "new", 2)])));
        model.pick(0);
        model.pick(1);

        model.set_plans_only(true);

        assert_eq!(model.row().map(|row| row.id.as_str()), Some("new"));
    }

    #[test]
    fn a_waiting_plan_is_picked_once_when_its_list_has_it() {
        let mut model = Model::default();
        model.focus(Some("w1"));
        model.set_plans_waiting(BTreeSet::from(["w1".to_owned()]));
        model.pick_waiting_plan();
        model.apply(&of("w1"), Ok(&plans(&[("w1", "old", 1), ("w1", "new", 2)])));
        model.pick_waiting_plan();
        let shown = model.row().map(|row| row.id.clone());
        model.pick(0);
        model.pick_waiting_plan();
        let picked = model.row().map(|row| row.id.clone());

        assert_eq!(
            (shown, picked),
            (Some("new".to_owned()), Some("old".to_owned()))
        );
    }

    #[test]
    fn an_artifact_is_found_by_identity_after_the_list_reorders() {
        let mut model = Model::default();
        model.focus(Some("w1"));
        model.apply(&of("w1"), Ok(&list(&[("w1", "a", 1), ("w1", "b", 1)])));
        let rows = list(&[("w1", "new", 3), ("w1", "a", 1), ("w1", "b", 1)]);
        model.apply(&of("w1"), Ok(&rows));

        let found =
            [("w1", "b"), ("w2", "b"), ("w1", "gone")].map(|(ws, id)| model.position(ws, id));
        assert_eq!(found, [Some(2), None, None]);
    }

    #[test]
    fn a_file_written_again_is_reported_once() {
        let row = |at: u64| {
            serde_json::json!({"artifacts": [
                {"ws": "w1", "id": "a", "kind": "evidence", "title": "a", "source": "receipts",
                 "path": "/w1/a.png", "at": at}
            ]})
            .to_string()
        };
        let mut model = Model::default();
        model.focus(Some("w1"));
        model.apply(&of("w1"), Ok(&row(1)));
        assert_eq!(model.take_rewritten(), Vec::<String>::new());

        model.apply(&of("w1"), Ok(&row(2)));
        assert_eq!(model.take_rewritten(), ["/w1/a.png"]);
        assert_eq!(model.take_rewritten(), Vec::<String>::new());
    }

    #[test]
    fn a_text_or_list_that_is_not_the_one_shown_is_dropped() {
        let mut model = Model::default();
        model.focus(Some("w1"));
        model.apply(&of("w1"), Ok(&list(&[("w1", "a", 1)])));

        assert!(!model.apply(&of("w2"), Ok(&list(&[]))));
        let other = ViewKey::Artifact("w1".to_owned(), "z".to_owned());
        assert!(!model.apply(&other, Ok(&list(&[("w1", "z", 1)]))));
        assert_eq!((model.own().count(), model.text()), (1, None));
    }

    #[test]
    fn a_failed_text_is_asked_for_again_only_after_a_list_read() {
        let mut model = Model::default();
        model.focus(Some("w1"));
        let rows = list(&[("w1", "a", 1)]);
        model.apply(&of("w1"), Ok(&rows));
        let key = ViewKey::Artifact("w1".to_owned(), "a".to_owned());
        assert_eq!(model.wanted_text(), Some(key.clone()));

        model.apply(&key, Err("gone".to_owned()));
        assert_eq!((model.failed_text(), model.wanted_text()), (true, None));

        assert!(model.apply(&of("w1"), Ok(&rows)));
        assert_eq!(model.wanted_text(), Some(key));
        assert!(!model.apply(&of("w1"), Ok(&rows)));
    }

    #[test]
    fn a_text_dropped_after_the_pick_moved_is_asked_for_again() {
        let mut model = Model::default();
        model.focus(Some("w1"));
        model.apply(&of("w1"), Ok(&list(&[("w1", "a", 1), ("w1", "b", 1)])));
        let first = model.wanted_text();
        model.pick(1);
        model.apply(
            &ViewKey::Artifact("w1".to_owned(), "a".to_owned()),
            Err("late".to_owned()),
        );
        model.pick(0);

        assert_eq!(model.wanted_text(), first);
    }

    #[test]
    fn automation_output_is_folded_and_a_plan_is_picked_over_a_newer_check() {
        let mut model = Model::default();
        model.focus(Some("w1"));
        let rows = serde_json::json!({"artifacts": [
            {"ws": "w1", "id": "c", "kind": "check", "title": "c", "source": "check", "at": 2},
            {"ws": "w1", "id": "p", "kind": "plan", "title": "p", "source": "tmp", "at": 1},
        ]});
        model.apply(&of("w1"), Ok(&rows.to_string()));
        let head = |category, open| ArtifactLine::Head {
            category,
            count: 1,
            open,
        };

        assert_eq!(model.row().map(|row| row.id.as_str()), Some("p"));
        assert_eq!(
            model.lines(model.rows().iter()),
            [
                head(ArtifactCategory::Plans, true),
                ArtifactLine::Row(1),
                head(ArtifactCategory::Checks, false),
            ]
        );
        model.fold(ArtifactCategory::Checks);
        assert_eq!(
            model.lines(model.rows().iter()).last(),
            Some(&ArtifactLine::Row(0))
        );
    }

    #[test]
    fn the_count_is_the_shown_workspaces_in_either_scope() {
        let mut model = Model::default();
        model.set_all(true);
        model.focus(Some("w1"));
        let rows = list(&[("w2", "a", 2), ("w1", "b", 1), ("@root", "c", 1)]);
        model.apply(&ViewKey::Artifacts(None), Ok(&rows));

        assert_eq!((model.rows().len(), model.own().count()), (3, 1));
    }

    #[test]
    fn a_change_rereads_only_a_list_it_touches() {
        let mut model = Model::default();
        model.focus(Some("w1"));

        let reads = [Some("w1"), Some("w2"), None].map(|ws| model.stale(ws));
        assert_eq!(reads, [Some(of("w1")), None, Some(of("w1"))]);
    }
}
