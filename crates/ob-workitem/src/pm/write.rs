//! What the item writes share, and the issue reads and assignment the tracker sync makes.

use super::{Provider, Ran, Refusal, WorkItem};

/// What `item edit` changes; an empty list or `None` leaves that part alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Edit {
    pub title: Option<String>,
    pub body: Option<String>,
    pub add_labels: Vec<String>,
    pub remove_labels: Vec<String>,
    pub add_assignees: Vec<String>,
    pub remove_assignees: Vec<String>,
}

/// An item to file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewItem {
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    /// The id of a parent item (an epic).
    pub parent: Option<String>,
}

/// What a failed command printed: stderr, else stdout.
#[must_use]
pub fn said(ran: &Ran) -> &str {
    if ran.stderr.is_empty() {
        &ran.stdout
    } else {
        &ran.stderr
    }
}

impl Provider<'_> {
    /// File a tech-debt item per `project-management.tech-debt`: a `label:<name>` value tags it, else it goes
    /// under that parent item; unset means no parent.
    pub(crate) fn create_tech_debt_item(&self, item: &NewItem) -> Result<WorkItem, Refusal> {
        let debt = self
            .settings
            .block
            .get("techDebt")
            .and_then(serde_json::Value::as_str);
        let mut filed = item.clone();

        match debt {
            Some(value) if value.starts_with("label:") => {
                let label = value.trim_start_matches("label:").trim();

                if !label.is_empty() {
                    filed.labels.push(label.to_owned());
                }
            }
            Some(value) if !value.is_empty() => filed.parent = Some(value.to_owned()),
            Some(_) | None => {}
        }

        self.create_item(&filed)
    }

    /// Add `login` to the open GitHub issue `id` unless they hold it; whether this call added them.
    /// The issue's `assignees` and `state`.
    fn read_issue(&self, id: &str) -> Result<serde_json::Value, Refusal> {
        let number = self.normalize(id);
        let repo = self.repo()?;
        let what = format!("github: reading #{number} failed");
        let said = self.cli.run(
            "gh",
            &[
                "issue",
                "view",
                &number,
                "-R",
                &repo,
                "--json",
                "assignees,state",
            ],
        );

        serde_json::from_str(&said.stdout)
            .ok()
            .filter(|_| said.ok)
            .ok_or(Refusal(what))
    }

    pub(crate) fn is_open(&self, id: &str) -> Result<bool, Refusal> {
        let issue = self.read_issue(id)?;

        Ok(issue.get("state").and_then(serde_json::Value::as_str) == Some("OPEN"))
    }

    /// # Errors
    /// The issue could not be read or written.
    pub fn assign_issue(&self, id: &str, login: &str) -> Result<bool, Refusal> {
        let issue = self.read_issue(id)?;
        let held = issue
            .get("assignees")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|who| who.get("login")?.as_str())
            .any(|name| name.eq_ignore_ascii_case(login));
        let open = issue.get("state").and_then(serde_json::Value::as_str) == Some("OPEN");

        if held || !open {
            return Ok(false);
        }
        let edit = Edit {
            add_assignees: vec!["@me".to_owned()],
            ..Edit::default()
        };

        self.edit_item(id, &edit).map(|()| true)
    }

    /// Run a write; `what` opens its failure message.
    ///
    /// # Errors
    /// The command failed.
    pub fn wrote(&self, program: &str, args: &[&str], what: &str) -> Result<(), Refusal> {
        let ran = self.cli.run(program, args);

        if ran.ok {
            Ok(())
        } else {
            Err(Refusal(format!("{what}: {}", said(&ran))))
        }
    }
}
