//! Read-only view for `cleanup` of the `project-management` tracker: the item a branch or workspace name stands
//! for and whether it is done.

use std::path::{Path, PathBuf};

use ob_tickets::github::{REPO_VIEW, issue_view};
use ob_tickets::jira::{Ticket, view};
use ob_tickets::{Kind, Tickets, is_digits, trailing_number};
use serde_json::Value;

use crate::cleanup_rounds::{Exec, ReadError};
use crate::cleanup_scan::ItemStatus;

/// A tracker bound to the folder its CLI runs in.
#[derive(Clone, Debug)]
pub(crate) struct Tracker {
    tickets: Tickets,
    block: Value,
    workspace_template: Option<String>,
    wt: PathBuf,
}

const fn status_of(done: bool) -> ItemStatus {
    if done {
        ItemStatus::Done
    } else {
        ItemStatus::Open
    }
}

impl Tracker {
    /// The tracker of a repo's resolved config, or none when it has no `project-management` block or the block's settings are unusable.
    pub(crate) fn from_config(config: &Value, wt: &Path) -> Option<Self> {
        let block = config.get("projectManagement")?;
        let text = |key: &str| block.get(key).and_then(Value::as_str);
        ob_config::tracker(block)?;
        let kind = Kind::from_name(text("name")?)?;

        Some(Self {
            tickets: Tickets::new(kind, text("project")?, text("url")),
            block: block.clone(),
            workspace_template: text("workspace").map(str::to_owned),
            wt: wt.to_path_buf(),
        })
    }

    /// The item id a branch (or a PR title) names.
    pub(crate) fn id_from_branch(&self, branch: &str) -> Option<String> {
        let found = ob_ws::item_id_of(Some(&self.block), Some(branch));

        (!found.is_empty()).then_some(found)
    }

    /// The workspace name for an item in `repo`.
    pub(crate) fn workspace_name(&self, id: &str, repo: &str) -> String {
        self.tickets
            .workspace_name(id, repo, self.workspace_template.as_deref(), None)
    }

    /// The item a workspace name stands for: the id this tracker would name the workspace after.
    pub(crate) fn named_item(&self, ws: &str, repo: &str) -> Option<String> {
        [
            self.id_from_branch(ws),
            Some(trailing_number(ws))
                .filter(|digits| is_digits(digits))
                .map(str::to_owned),
        ]
        .into_iter()
        .flatten()
        .find(|id| self.workspace_name(id, repo) == ws)
    }

    /// Whether the item is done; none when it cannot be read, an error when the repo of a GitHub project number cannot be told.
    pub(crate) fn status(
        &self,
        id: &str,
        exec: &dyn Exec,
    ) -> Result<Option<ItemStatus>, ReadError> {
        match self.tickets.kind() {
            Kind::Github => self.github_status(id, exec),
            Kind::Jira => Ok(self.jira_status(id, exec)),
        }
    }

    fn github_status(&self, id: &str, exec: &dyn Exec) -> Result<Option<ItemStatus>, ReadError> {
        let repo = self.github_repo(exec)?;
        let number = self.tickets.normalize(id);
        let words = issue_view(&number, &repo, "state", ".state");
        let said = exec.run(&[&["gh"], words.as_slice()].concat(), &self.wt);

        Ok((said.ok && !said.stdout.is_empty()).then(|| status_of(said.stdout == "CLOSED")))
    }

    fn jira_status(&self, id: &str, exec: &dyn Exec) -> Option<ItemStatus> {
        let key = self.tickets.normalize(id);
        let said = exec.run(&[&["jira"], view(&key).as_slice()].concat(), &self.wt);
        let category = said
            .ok
            .then(|| Ticket::parse(&said.stdout))
            .flatten()?
            .category?;

        Some(status_of(category == "done"))
    }

    /// `owner/repo`: the project itself, or the repo `gh` says the folder belongs to.
    fn github_repo(&self, exec: &dyn Exec) -> Result<String, ReadError> {
        if let Some(repo) = self.tickets.repo() {
            return Ok(repo.to_owned());
        }
        let said = exec.run(&[&["gh"], REPO_VIEW.as_slice()].concat(), &self.wt);

        if !said.ok || said.stdout.is_empty() {
            let why = if said.stderr.is_empty() {
                "gh printed nothing"
            } else {
                &said.stderr
            };

            return Err(ReadError::new(format!(
                "github: cannot tell which repo '{}' belongs to: {why}",
                self.wt.display()
            )));
        }

        Ok(said.stdout)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn github() -> Tracker {
        Tracker::from_config(
            &json!({"projectManagement": {"name": "github", "project": "o/r"}}),
            Path::new("/w"),
        )
        .expect("usable")
    }

    #[rstest]
    #[case("12", "app", "gh-app-12")]
    #[case("#12", "app", "gh-app-12")]
    fn github_names_a_workspace_after_repo_and_number(
        #[case] id: &str,
        #[case] repo: &str,
        #[case] want: &str,
    ) {
        assert_eq!(github().workspace_name(id, repo), want);
    }

    #[test]
    fn a_workspace_name_leads_back_to_its_item() {
        assert_eq!(
            github().named_item("gh-app-12", "app"),
            Some("12".to_owned())
        );
        assert_eq!(github().named_item("w1", "app"), None);
    }

    #[rstest]
    #[case::no_block(json!({}))]
    #[case::unknown_tracker(json!({"projectManagement": {"name": "svn", "project": "x"}}))]
    #[case::bad_github_project(json!({"projectManagement": {"name": "github", "project": "nope"}}))]
    #[case::bad_template(json!({"projectManagement": {"name": "github", "project": "o/r", "branch": "x-{number}"}}))]
    #[case::bad_jira_key(json!({"projectManagement": {"name": "jira", "project": "1x"}}))]
    fn unusable_settings_mean_no_tracker(#[case] config: Value) {
        assert!(Tracker::from_config(&config, Path::new("/w")).is_none());
    }
}
