//! The work-item tracker a repo's `project-management` block names, as `cleanup` reads it: which item a branch or a workspace name stands
//! for and whether the item is done (`src/pm/github.ts` and `src/pm/jira.ts`, read side only).

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::cleanup_rounds::{Exec, ReadError};
use crate::cleanup_scan::ItemStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Github,
    Jira,
}

/// A tracker bound to the folder its CLI runs in.
#[derive(Clone, Debug)]
pub(crate) struct Tracker {
    kind: Kind,
    project: String,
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

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// The digits that end `text` (ignoring trailing blanks when `blanks`), if any.
fn trailing_digits(text: &str, blanks: bool) -> Option<&str> {
    let text = if blanks { text.trim_end() } else { text };
    let start = text
        .rfind(|letter: char| !letter.is_ascii_digit())
        .map_or(0, |at| at.saturating_add(1));

    text.get(start..).filter(|digits| !digits.is_empty())
}

/// `{name}` placeholders filled from `vars`; one with no value stays as written.
fn render(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = template;

    while let Some(open) = rest.find('{') {
        let (before, from) = rest.split_at(open);
        out.push_str(before);
        let named = from
            .strip_prefix('{')
            .and_then(|tail| tail.split_once('}'))
            .filter(|(name, _after)| {
                !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_lowercase())
            });
        let Some((name, after)) = named else {
            out.push('{');
            rest = from.strip_prefix('{').unwrap_or_default();
            continue;
        };

        if let Some((_key, value)) = vars.iter().find(|(key, _value)| *key == name) {
            out.push_str(value);
        } else {
            out.push('{');
            out.push_str(name);
            out.push('}');
        }
        rest = after;
    }
    out.push_str(rest);

    out
}

impl Tracker {
    /// The tracker of a repo's resolved config, or none when it has no `project-management` block or the block's settings are unusable.
    pub(crate) fn from_config(config: &Value, wt: &Path) -> Option<Self> {
        let block = config.get("projectManagement")?;
        let text = |key: &str| block.get(key).and_then(Value::as_str);
        let project = text("project").filter(|name| !name.is_empty())?;
        let kind = match text("name")? {
            "github" => Kind::Github,
            "jira" => Kind::Jira,
            _ => return None,
        };
        let usable = match kind {
            Kind::Github => {
                (ob_ws::is_owner_repo(project) || is_digits(project))
                    && text("branch").is_none_or(|template| {
                        template.is_empty() || ob_ws::template_fits(template)
                    })
            }
            Kind::Jira => ob_ws::is_jira_key(&project.to_uppercase()),
        };

        usable.then(|| Self {
            kind,
            project: project.to_owned(),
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

    /// `123` and `#123` become `123`; for Jira `123` and `eng-123` become `ENG-123`.
    fn normalize(&self, id: &str) -> String {
        match self.kind {
            Kind::Github => id.strip_prefix('#').unwrap_or(id).to_owned(),
            Kind::Jira if is_digits(id) => format!("{}-{id}", self.project.to_uppercase()),
            Kind::Jira => id.to_uppercase(),
        }
    }

    /// The workspace name for an item in `repo`.
    pub(crate) fn workspace_name(&self, id: &str, repo: &str) -> String {
        let default = match self.kind {
            Kind::Github => ["gh-{repo", "}-{number}"].concat(),
            Kind::Jira => ["{id", "}"].concat(),
        };
        let template = self.workspace_template.as_deref().unwrap_or(&default);
        let id = self.normalize(id);
        let number = trailing_digits(&id, true).unwrap_or(&id).to_owned();

        render(
            template,
            &[("id", &id), ("number", &number), ("repo", repo)],
        )
    }

    /// The item a workspace name stands for: the id this tracker would name the workspace after.
    pub(crate) fn named_item(&self, ws: &str, repo: &str) -> Option<String> {
        [
            self.id_from_branch(ws),
            trailing_digits(ws, false).map(str::to_owned),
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
        match self.kind {
            Kind::Github => self.github_status(id, exec),
            Kind::Jira => Ok(self.jira_status(id, exec)),
        }
    }

    fn github_status(&self, id: &str, exec: &dyn Exec) -> Result<Option<ItemStatus>, ReadError> {
        let repo = self.github_repo(exec)?;
        let said = exec.run(
            &[
                "gh",
                "issue",
                "view",
                &self.normalize(id),
                "-R",
                &repo,
                "--json",
                "state",
                "-q",
                ".state",
            ],
            &self.wt,
        );

        Ok((said.ok && !said.stdout.is_empty()).then(|| status_of(said.stdout == "CLOSED")))
    }

    fn jira_status(&self, id: &str, exec: &dyn Exec) -> Option<ItemStatus> {
        let said = exec.run(
            &["jira", "issue", "view", &self.normalize(id), "--raw"],
            &self.wt,
        );
        let raw: Option<Value> = if said.ok {
            serde_json::from_str(&said.stdout).ok()
        } else {
            None
        };
        let category = raw
            .as_ref()
            .and_then(|ticket| ticket.pointer("/fields/status/statusCategory/key"))
            .and_then(Value::as_str)?;

        Some(status_of(category == "done"))
    }

    /// `owner/repo`: the project itself, or the repo `gh` says the folder belongs to.
    fn github_repo(&self, exec: &dyn Exec) -> Result<String, ReadError> {
        if ob_ws::is_owner_repo(&self.project) {
            return Ok(self.project.clone());
        }
        let said = exec.run(
            &[
                "gh",
                "repo",
                "view",
                "--json",
                "nameWithOwner",
                "-q",
                ".nameWithOwner",
            ],
            &self.wt,
        );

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

    #[rstest]
    #[case("{id}-{x}", "ENG-1-{x}")]
    #[case("{repo}/{number}", "app/1")]
    #[case("{", "{")]
    fn render_leaves_unknown_names_alone(#[case] template: &str, #[case] want: &str) {
        assert_eq!(
            render(
                template,
                &[("id", "ENG-1"), ("repo", "app"), ("number", "1")]
            ),
            want
        );
    }
}
