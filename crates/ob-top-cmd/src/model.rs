use std::collections::BTreeMap;

use ob_termtext::strip_control;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Merged,
    Mergeable,
    Failing,
    Conflict,
    Pending,
    Blocked,
    Closed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewerState {
    Reviewing,
    Reviewed,
    Changes,
    Comments,
    Limited,
    Skipped,
    Failed,
    #[serde(rename = "none")]
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppStatus {
    Stopped,
    Starting,
    Running,
    Exited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ide {
    Vscode,
    Zed,
    Webstorm,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Reviewer {
    pub name: String,
    pub state: ReviewerState,
    pub detail: Option<String>,
    pub url: Option<String>,
}

/// 1-based from the bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Layer {
    #[serde(rename = "n")]
    pub index: u64,
    pub of: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pr {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub draft: bool,
    pub dir: String,
    #[serde(default)]
    pub stack: Vec<u64>,
    pub layer: Option<Layer>,
    pub claimed: Option<bool>,
    #[serde(default)]
    pub reviewers: Vec<Reviewer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrTarget {
    pub repo: String,
    pub number: u64,
    pub dir: String,
    pub draft: bool,
    pub stack: Vec<u64>,
}

impl Pr {
    #[must_use]
    pub fn target(&self) -> PrTarget {
        PrTarget {
            repo: self.repo.clone(),
            number: self.number,
            dir: self.dir.clone(),
            draft: self.draft,
            stack: self.stack.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Link {
    pub label: String,
    pub url: String,
    pub pr: Option<Pr>,
    pub status: Option<Status>,
    pub item: Option<Item>,
}

/// The host works out the URL.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct App {
    pub repo: String,
    pub id: String,
    pub label: String,
    pub status: AppStatus,
    pub available: bool,
    pub port: Option<u32>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Custom {
    pub repo: String,
    pub id: String,
    pub label: String,
    pub side: Side,
    pub run: bool,
    pub env: BTreeMap<String, String>,
    pub url: Option<String>,
    pub text: Option<String>,
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Snapshot {
    pub ws: String,
    pub dir: String,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub apps: Vec<App>,
    pub headline: Option<String>,
    pub title: Option<String>,
    pub usage: Option<String>,
    pub ide: Option<Ide>,
    pub editor: Option<String>,
    pub panes: Option<Vec<String>>,
    pub back: Option<String>,
    #[serde(default)]
    pub cleanup: bool,
    pub message: Option<String>,
    #[serde(default)]
    pub custom: Vec<Custom>,
}

fn scrub(text: &mut String) {
    *text = strip_control(text);
}

fn scrub_reviewer(reviewer: &mut Reviewer) {
    scrub(&mut reviewer.name);
    scrub_some(&mut reviewer.detail);
}

fn scrub_some(text: &mut Option<String>) {
    if let Some(inner) = text {
        scrub(inner);
    }
}

impl Snapshot {
    /// Strips control characters from every text a PR author, reviewer, config or log wrote, so none can move the cursor or restyle
    /// the terminal.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        for link in &mut self.links {
            scrub(&mut link.label);

            if let Some(item) = &mut link.item {
                scrub(&mut item.id);
                scrub(&mut item.title);
                scrub(&mut item.status);
            }

            if let Some(pr) = &mut link.pr {
                scrub(&mut pr.title);
                pr.reviewers.iter_mut().for_each(scrub_reviewer);
            }
        }

        for app in &mut self.apps {
            scrub(&mut app.label);
        }

        for custom in &mut self.custom {
            scrub(&mut custom.label);
            scrub_some(&mut custom.text);
        }

        scrub_some(&mut self.headline);
        scrub_some(&mut self.title);
        scrub_some(&mut self.usage);
        scrub_some(&mut self.message);

        self
    }
}
