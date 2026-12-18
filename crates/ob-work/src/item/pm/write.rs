//! The write side of the provider: file an item and replace an item's body.
//!
//! Each call is one `gh` or `jira` command, worded as the TypeScript provider worded it, so a recorded table of
//! commands is the whole contract.

use super::{Kind, Provider, Ran, Refusal, WorkItem, is_digits};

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

    /// File a tech-debt item where `project-management.tech-debt` says: tagged with the label of a `label:<name>` value,
    /// else under that parent item; unset files it with no parent.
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

    /// Replace an item's body.
    pub(crate) fn update_item_body(&self, id: &str, body: &str) -> Result<(), Refusal> {
        let id = self.normalize(id);
        let (program, args, what) = match self.settings.kind {
            Kind::Github => {
                let repo = self.repo()?;

                (
                    "gh",
                    vec![
                        "issue".to_owned(),
                        "edit".to_owned(),
                        id.clone(),
                        "-R".to_owned(),
                        repo,
                        "--body".to_owned(),
                        body.to_owned(),
                    ],
                    format!("github: updating #{id} failed"),
                )
            }
            Kind::Jira => (
                "jira",
                vec![
                    "issue".to_owned(),
                    "edit".to_owned(),
                    id.clone(),
                    "-b".to_owned(),
                    body.to_owned(),
                    "--no-input".to_owned(),
                ],
                format!("jira: updating {id} failed"),
            ),
        };
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let ran = self.cli.run(program, &refs);

        if ran.ok {
            Ok(())
        } else {
            Err(Refusal(format!("{what}: {}", said(&ran))))
        }
    }
}
