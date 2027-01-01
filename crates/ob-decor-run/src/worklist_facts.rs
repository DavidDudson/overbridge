//! Local facts per cached worklist row (priority class from check-queue rules, silenced); the Tickets pane and `GET /view/worklist` rank on it.

use ob_env::Env;
use ob_git::worktree::Git;
use ob_proto::gui::WorkRow;
use ob_refresh::worklist::{Row, classes};
use ob_view::worklist::{Facts, RowClass};

fn row_of(row: &WorkRow) -> Row {
    Row {
        repo: row.repo.clone(),
        repos: row.repos.clone(),
        id: row.id.clone(),
        title: row.title.clone(),
        status: serde_json::to_value(row.status)
            .ok()
            .and_then(|status| status.as_str().map(str::to_owned))
            .unwrap_or_default(),
        labels: row.labels.clone(),
        blocked_by: row.blocked_by.clone(),
        parent: row.parent.clone(),
        priority: row.priority.map(f64::from),
        kind: row.kind.clone(),
        updated_at: row.updated_at.clone(),
    }
}

/// The facts of `rows`, classes in the order of the rows.
#[must_use]
pub fn worklist_facts(env: &Env, git: &dyn Git, rows: &[WorkRow]) -> Facts {
    let urls: Vec<String> = rows.iter().map(|row| row.url.clone()).collect();
    let loaded: Vec<Row> = rows.iter().map(row_of).collect();
    let held = serde_json::json!({ "at": 1, "rows": rows, "notes": [] });

    let items = ob_fs::closeness::items(&env.meta());

    Facts {
        decor: None,
        behind: rows
            .iter()
            .map(|row| {
                ob_worklist::row_repos(row)
                    .into_iter()
                    .map(|repo| items.of(repo, &row.id))
                    .min()
                    .unwrap_or(ob_fs::closeness::NOT_STARTED)
            })
            .collect(),
        classes: classes(env, git, &loaded)
            .into_iter()
            .map(|class| {
                class.map(|found| RowClass {
                    name: found.name,
                    rank: found.rank,
                })
            })
            .collect(),
        silenced: crate::silence::silenced_among(
            &env.meta(),
            &ob_prlist::Lists::default(),
            Some(&held),
            &urls,
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use ob_proto::gui::WorkStatus;
    use pretty_assertions::assert_eq;

    use super::*;

    struct Committed;

    impl Git for Committed {
        fn head(&self, _: &Path) -> String {
            String::new()
        }

        fn changed(&self, _: &Path) -> Vec<String> {
            Vec::new()
        }

        fn toplevel(&self, _: &Path) -> Option<PathBuf> {
            None
        }

        fn show(&self, _: &Path, _: &str) -> Option<String> {
            Some("version: 1\ncheck-queue:\n  priority-rules:\n    - priority: low\n      label: ^slow$\n".to_owned())
        }
    }

    #[test]
    fn a_row_takes_its_repos_class_and_the_users_silence() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().to_path_buf();
        let url = "https://github.com/o/app/issues/1";
        let row = WorkRow {
            repo: "app".to_owned(),
            repos: None,
            id: "1".to_owned(),
            title: "slow one".to_owned(),
            url: url.to_owned(),
            status: WorkStatus::Todo,
            state: None,
            labels: vec!["slow".to_owned()],
            blocked_by: Vec::new(),
            finished_blockers: Vec::new(),
            subtask_progress: None,
            parent: None,
            epic: None,
            epic_title: None,
            epic_progress: None,
            level: None,
            initiative: None,
            initiative_title: None,
            links: Vec::new(),
            guesses: Vec::new(),
            priority: None,
            place: None,
            kind: None,
            updated_at: "2026-01-01".to_owned(),
            owner: None,
            pr: None,
            frees: None,
            decor: None,
            ranking: None,
        };
        let meta = root.join(".overbridge");
        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(
            meta.join("silenced.json"),
            serde_json::json!({"items": {url: {"state": "silenced", "at": "2026-01-02T00:00:00Z"}}})
                .to_string(),
        )
        .expect("silenced");
        std::fs::write(
            root.join("repos.toml"),
            "[repos.app]\nurl = \"u\"\ndefault_branch = \"main\"\n",
        )
        .expect("repos");
        let env = Env {
            cwd: root.clone(),
            root,
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };

        let facts = worklist_facts(&env, &Committed, &[row]);

        assert_eq!(
            (
                facts
                    .classes
                    .into_iter()
                    .map(|class| class.map(|found| found.name))
                    .collect::<Vec<_>>(),
                facts.silenced.into_iter().collect::<Vec<_>>(),
            ),
            (vec![Some("low".to_owned())], vec![url.to_owned()])
        );
    }
}
