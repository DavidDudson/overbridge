use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    Left,
    Right,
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

/// A PR or work item link. Only whether it has a PR, a status and an item counts here.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Link {
    pub label: String,
    pub url: String,
    pub pr: Option<Value>,
    pub status: Option<Value>,
    pub item: Option<Value>,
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

/// A claimed repo's folder and what names its IDE.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Project {
    pub repo: String,
    pub dir: String,
    pub ide: Option<Ide>,
    pub editor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Snapshot {
    pub ws: String,
    pub dir: String,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub apps: Vec<App>,
    pub ide: Option<Ide>,
    pub editor: Option<String>,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub custom: Vec<Custom>,
}
