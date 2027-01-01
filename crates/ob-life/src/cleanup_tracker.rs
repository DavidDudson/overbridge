//! Read-only view for `cleanup` of the `project-management` tracker: the item a branch or workspace name stands
//! for and whether it is done.

use std::path::{Path, PathBuf};

use ob_tickets::{Said, StatusProvider, Tickets, is_digits, trailing_number};
use serde_json::Value;

use crate::cleanup_rounds::{Exec, ReadError};
use crate::cleanup_scan::ItemStatus;
use crate::names;

/// A tracker bound to the folder its CLI runs in.
#[derive(Clone, Debug)]
pub(crate) struct Tracker {
    tickets: Tickets,
    block: Value,
    workspace_template: Option<String>,
    wt: PathBuf,
    port: StatusProvider,
}

const fn status_of(done: bool) -> ItemStatus {
    if done {
        ItemStatus::Done
    } else {
        ItemStatus::Open
    }
}

impl Tracker {
    /// The tracker of a repo's resolved config, or none when it has no `project-management` block, the block's settings are unusable or no port serves it.
    pub(crate) fn from_config(config: &Value, wt: &Path, ports: &[StatusProvider]) -> Option<Self> {
        let block = config.get("projectManagement")?;
        let text = |key: &str| block.get(key).and_then(Value::as_str);
        ob_config::tracker(block)?;
        let name = text("name")?;
        let port = *ports.iter().find(|port| port.name == name)?;

        Some(Self {
            tickets: Tickets::new(port.style, text("project")?, text("url")),
            block: block.clone(),
            workspace_template: text("workspace").map(str::to_owned),
            wt: wt.to_path_buf(),
            port,
        })
    }

    /// The item id a branch (or a PR title) names.
    pub(crate) fn id_from_branch(&self, branch: &str) -> Option<String> {
        let found = ob_ws::item_id_of(Some(&self.block), Some(branch));

        (!found.is_empty()).then_some(found)
    }

    /// The name for an item in `repo` with no title read, so `{title}` renders as the id.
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

    /// The item a workspace's topic records, which leads back to it where a titled name cannot.
    pub(crate) fn topic_item(&self, topic: &str, repo: &str) -> Option<String> {
        topic
            .strip_prefix("item:")?
            .strip_prefix(repo)?
            .strip_prefix(':')
            .map(|id| self.tickets.normalize(id))
    }

    /// The item workspace `ws` stands for. A titled name can read as another item's, so the topic goes first there.
    pub(crate) fn item_of(&self, ws: &str, topic: Option<&str>, repo: &str) -> Option<String> {
        let titled = self
            .workspace_template
            .as_deref()
            .is_some_and(|template| template.contains("{title}"));
        let named = || {
            self.named_item(ws, repo)
                .or_else(|| self.named_item(names::unsuffixed(ws), repo))
        };
        let recorded = || self.topic_item(topic?, repo);

        if titled {
            recorded().or_else(named)
        } else {
            named().or_else(recorded)
        }
    }

    /// Whether the item is done; none when it cannot be read, an error when the tracker cannot tell where to look.
    pub(crate) fn status(
        &self,
        id: &str,
        exec: &dyn Exec,
    ) -> Result<Option<ItemStatus>, ReadError> {
        let run = |argv: &[&str]| {
            let ran = exec.run(argv, &self.wt);

            Said {
                ok: ran.ok,
                stdout: ran.stdout,
                stderr: ran.stderr,
            }
        };

        (self.port.done)(&self.tickets, id, &self.wt, &run)
            .map(|done| done.map(status_of))
            .map_err(ReadError::new)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    const PORTS: [StatusProvider; 2] = [
        ob_provider_github_issues_run::STATUS,
        ob_provider_jira_run::STATUS,
    ];

    pub(crate) fn tracker() -> Tracker {
        Tracker::from_config(
            &json!({"projectManagement": {"name": "github", "project": "o/r"}}),
            Path::new("/w"),
            &PORTS,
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
        assert_eq!(tracker().workspace_name(id, repo), want);
    }

    #[test]
    fn a_workspace_name_leads_back_to_its_item() {
        let tracker = tracker();

        assert_eq!(
            tracker.named_item("gh-app-12", "app"),
            Some("12".to_owned())
        );
        assert_eq!(tracker.named_item("w1", "app"), None);
        assert_eq!(
            tracker.topic_item("item:app:#12", "app"),
            Some("12".to_owned())
        );
        assert_eq!(tracker.topic_item("item:app-two:12", "app"), None);
        assert_eq!(tracker.topic_item("task:app:spike", "app"), None);
    }

    #[rstest]
    #[case::titled_trusts_the_topic(Some("{title}"), "5")]
    #[case::numbered_trusts_the_name(None, "404")]
    fn a_name_that_reads_as_another_item(#[case] template: Option<&str>, #[case] want: &str) {
        let found = Tracker {
            workspace_template: template.map(str::to_owned),
            ..tracker()
        };
        let ws = found.workspace_name("404", "app");

        assert_eq!(
            found.item_of(&ws, Some("item:app:5"), "app").as_deref(),
            Some(want)
        );
    }

    #[rstest]
    #[case::no_block(json!({}))]
    #[case::unknown_tracker(json!({"projectManagement": {"name": "svn", "project": "x"}}))]
    #[case::bad_github_project(json!({"projectManagement": {"name": "github", "project": "nope"}}))]
    #[case::bad_template(json!({"projectManagement": {"name": "github", "project": "o/r", "branch": "x-{number}"}}))]
    #[case::bad_jira_key(json!({"projectManagement": {"name": "jira", "project": "1x"}}))]
    fn unusable_settings_mean_no_tracker(#[case] config: Value) {
        assert!(Tracker::from_config(&config, Path::new("/w"), &PORTS).is_none());
    }
}
