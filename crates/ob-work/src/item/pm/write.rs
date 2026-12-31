//! The provider's write side: file an item, replace an item's body. Each call is one `gh` or `jira` command, so a
//! command table is the whole contract.

use super::{Kind, Provider, Ran, Refusal, Rest, WorkItem, fill, is_digits};

/// What `item edit` changes; an empty list or `None` leaves that part alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Edit {
    pub title: Option<String>,
    pub body: Option<String>,
    pub add_labels: Vec<String>,
    pub remove_labels: Vec<String>,
    pub add_assignees: Vec<String>,
    pub remove_assignees: Vec<String>,
}

/// An item to file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewItem {
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    /// The id of a parent item (an epic).
    pub parent: Option<String>,
}

/// What a failed command printed: stderr, else stdout.
pub(super) fn said(ran: &Ran) -> &str {
    if ran.stderr.is_empty() {
        &ran.stdout
    } else {
        &ran.stderr
    }
}

/// The key a ticket URL or line ends with: `[A-Z][A-Z0-9_]*-\d+` after a word boundary, then only whitespace.
fn trailing_key(text: &str) -> Option<&str> {
    let text = text.trim_end();
    let digits = text.bytes().rev().take_while(u8::is_ascii_digit).count();
    let (head, number) = text.split_at(text.len().checked_sub(digits)?);
    let word = head.strip_suffix('-')?;
    let start = word
        .bytes()
        .rposition(|byte| !(byte.is_ascii_alphanumeric() || byte == b'_'))
        .map_or(0, |at| at.saturating_add(1));
    let key = word.get(start..)?;
    let upper = key
        .bytes()
        .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_');

    if number.is_empty()
        || !upper
        || !key
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_uppercase())
    {
        return None;
    }

    text.get(start..)
}

impl Provider<'_> {
    /// File `item`; its parent, when it has one, is linked after it exists.
    pub(crate) fn create_item(&self, item: &NewItem) -> Result<WorkItem, Refusal> {
        match self.settings.kind {
            Kind::Github => self.create_issue(item),
            Kind::Jira => self.create_ticket(item),
        }
    }

    fn create_issue(&self, item: &NewItem) -> Result<WorkItem, Refusal> {
        let repo = self.repo()?;
        let mut args: Vec<&str> = vec![
            "issue",
            "create",
            "-R",
            &repo,
            "--title",
            &item.title,
            "--body",
            &item.body,
        ];

        for label in &item.labels {
            args.push("--label");
            args.push(label);
        }
        let created = self.cli.run("gh", &args);

        if !created.ok {
            return Err(Refusal(format!(
                "github: creating the issue failed: {}",
                said(&created)
            )));
        }
        let url = created
            .stdout
            .trim()
            .rsplit('\n')
            .next()
            .unwrap_or_default();
        let number = url
            .rsplit_once("/issues/")
            .map(|(_, tail)| tail)
            .filter(|tail| is_digits(tail))
            .ok_or_else(|| {
                Refusal(format!(
                    "github: gh created an issue but printed no issue URL: {}",
                    created.stdout
                ))
            })?;

        if let Some(parent) = &item.parent {
            let parent = parent.strip_prefix('#').unwrap_or(parent);
            // sub-issue links take the issue's database id, not its number
            let database = self.cli.run(
                "gh",
                &["api", &format!("repos/{repo}/issues/{number}"), "-q", ".id"],
            );
            let link = if database.ok {
                self.cli.run(
                    "gh",
                    &[
                        "api",
                        "-X",
                        "POST",
                        &format!("repos/{repo}/issues/{parent}/sub_issues"),
                        "-F",
                        &format!("sub_issue_id={}", database.stdout),
                    ],
                )
            } else {
                database
            };

            if !link.ok {
                return Err(Refusal(format!(
                    "github: created {url} but could not attach it to #{parent}: {}",
                    said(&link)
                )));
            }
        }

        Ok(WorkItem {
            id: number.to_owned(),
            title: item.title.clone(),
            url: url.to_owned(),
        })
    }

    fn create_ticket(&self, item: &NewItem) -> Result<WorkItem, Refusal> {
        let kind = self
            .settings
            .block
            .get("issueType")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Task");
        let parent = item.parent.as_deref().map(|id| self.normalize(id));
        let mut args: Vec<&str> = vec![
            "issue",
            "create",
            "-p",
            &self.key,
            "-t",
            kind,
            "-s",
            &item.title,
            "-b",
            &item.body,
            "--no-input",
        ];

        for label in &item.labels {
            args.push("-l");
            args.push(label);
        }

        if let Some(parent) = &parent {
            args.push("-P");
            args.push(parent);
        }
        let created = self.cli.run("jira", &args);

        if !created.ok {
            return Err(Refusal(format!(
                "jira: creating the ticket failed: {}",
                said(&created)
            )));
        }
        // jira-cli prints the new ticket's browse URL on the last line
        let key = trailing_key(&created.stdout).ok_or_else(|| {
            Refusal(format!(
                "jira: jira-cli created a ticket but printed no key: {}",
                created.stdout
            ))
        })?;

        Ok(WorkItem {
            id: key.to_owned(),
            title: item.title.clone(),
            url: self.browse(key),
        })
    }

    /// Give a ticket just filed the `sync` fields and labels; what was left unset, and why.
    pub(crate) fn fill_new(&self, id: &str) -> Vec<String> {
        let sync = self.settings.block.get("sync").filter(|sync| {
            self.settings.kind == Kind::Jira
                && (sync.get("fields").is_some() || sync.get("labels").is_some())
        });

        sync.map_or_else(Vec::new, |sync| {
            Rest::load(&|key: &str| std::env::var(key).ok())
                .and_then(|rest| fill(&rest, id, sync, rest.board()))
                .unwrap_or_else(|why| vec![why])
        })
    }

    /// Write `value` to the ticket's `sync.estimate-field` when that is blank, and say what became of it.
    pub(crate) fn write_estimate(&self, id: &str, value: &str) -> Result<String, Refusal> {
        let field = self
            .settings
            .block
            .pointer("/sync/estimateField")
            .and_then(serde_json::Value::as_str)
            .filter(|_| self.settings.kind == Kind::Jira)
            .ok_or_else(|| {
                Refusal("project-management.sync.estimate-field is not set for jira".to_owned())
            })?;

        Rest::load(&|key: &str| std::env::var(key).ok())
            .and_then(|rest| super::write_estimate(&rest, &self.normalize(id), field, value))
            .map(|answer| answer.to_string())
            .map_err(Refusal)
    }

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

    /// The GitHub repo whose cached reads a write makes old.
    pub(crate) fn cached_repo(&self) -> Option<String> {
        match self.settings.kind {
            Kind::Github => self.repo().ok(),
            Kind::Jira => None,
        }
    }

    /// Change an item's title, body, labels and assignees.
    pub(crate) fn edit_item(&self, id: &str, edit: &Edit) -> Result<(), Refusal> {
        match self.settings.kind {
            Kind::Github => self.edit_issue(id, edit),
            Kind::Jira => self.edit_ticket(id, edit),
        }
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

    pub(crate) fn assign_issue(&self, id: &str, login: &str) -> Result<bool, Refusal> {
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

        self.edit_issue(id, &edit).map(|()| true)
    }

    fn edit_issue(&self, id: &str, edit: &Edit) -> Result<(), Refusal> {
        let number = self.normalize(id);
        let repo = self.repo()?;
        let lists = [
            ("--add-label", &edit.add_labels),
            ("--remove-label", &edit.remove_labels),
            ("--add-assignee", &edit.add_assignees),
            ("--remove-assignee", &edit.remove_assignees),
        ];
        let args: Vec<&str> = ["issue", "edit", &number, "-R", &repo]
            .into_iter()
            .chain(edit.title.iter().flat_map(|title| ["--title", title]))
            .chain(edit.body.iter().flat_map(|body| ["--body", body]))
            .chain(
                lists
                    .iter()
                    .flat_map(|(flag, names)| names.iter().flat_map(|name| [*flag, name])),
            )
            .collect();

        self.wrote("gh", &args, &format!("github: updating #{number} failed"))
    }

    fn edit_ticket(&self, id: &str, edit: &Edit) -> Result<(), Refusal> {
        let ticket = self.normalize(id);
        let what = format!("jira: updating {ticket} failed");
        let assignee = self.ticket_assignee(id, edit)?;
        // jira-cli removes a label named with a leading `-`
        let removed: Vec<String> = edit
            .remove_labels
            .iter()
            .map(|name| format!("-{name}"))
            .collect();
        let changes: Vec<&str> = edit
            .title
            .iter()
            .flat_map(|title| ["-s", title])
            .chain(edit.body.iter().flat_map(|body| ["-b", body]))
            .chain(
                edit.add_labels
                    .iter()
                    .chain(&removed)
                    .flat_map(|label| ["-l", label]),
            )
            .collect();

        if !changes.is_empty() {
            let args: Vec<&str> = ["issue", "edit", &ticket]
                .into_iter()
                .chain(changes)
                .chain(["--no-input"])
                .collect();
            self.wrote("jira", &args, &what)?;
        }
        assignee.map_or(Ok(()), |who| {
            self.wrote("jira", &["issue", "assign", &ticket, &who], &what)
        })
    }

    /// `name`, with `@me` read as the signed-in Jira login.
    fn jira_login(&self, name: &str) -> Result<String, Refusal> {
        if name != "@me" {
            return Ok(name.to_owned());
        }
        let said = self.cli.run("jira", &["me"]);

        if said.ok {
            Ok(said.stdout)
        } else {
            Err(Refusal("jira: cannot read your login".to_owned()))
        }
    }

    /// Who `edit` leaves on a Jira ticket, which holds one assignee; `x` unassigns, none keeps it.
    fn ticket_assignee(&self, id: &str, edit: &Edit) -> Result<Option<String>, Refusal> {
        match (
            edit.add_assignees.as_slice(),
            edit.remove_assignees.as_slice(),
        ) {
            ([], []) => Ok(None),
            ([], removed) => {
                let removed = removed
                    .iter()
                    .map(|name| self.jira_login(name))
                    .collect::<Result<Vec<_>, _>>()?;
                let ticket = self
                    .ticket(id)
                    .ok_or_else(|| Refusal("jira: cannot read the assignee".to_owned()))?;
                let held = ["name", "displayName", "emailAddress"]
                    .iter()
                    .filter_map(|key| ticket.pointer(&format!("/fields/assignee/{key}"))?.as_str())
                    .any(|held| removed.iter().any(|name| name.eq_ignore_ascii_case(held)));

                Ok(held.then(|| "x".to_owned()))
            }
            ([who], _) => self.jira_login(who).map(Some),
            _ => Err(Refusal("jira: a ticket takes one assignee".to_owned())),
        }
    }

    /// Run a write; `what` opens its failure message.
    pub(super) fn wrote(&self, program: &str, args: &[&str], what: &str) -> Result<(), Refusal> {
        let ran = self.cli.run(program, args);

        if ran.ok {
            Ok(())
        } else {
            Err(Refusal(format!("{what}: {}", said(&ran))))
        }
    }
}
