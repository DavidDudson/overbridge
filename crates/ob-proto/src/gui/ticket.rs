use serde::{Deserialize, Serialize};

/// One ticket, issue or project as the full-screen reader draws it. Every string is tracker text: data, never markup to trust.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TicketDoc {
    pub id: String,
    /// `owner/name` for a GitHub issue, empty for a Jira ticket or a project.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repo: String,
    /// What the tracker calls it: `Story`, `Epic`, `Issue`, `Project`.
    pub kind: String,
    pub title: String,
    pub url: String,
    pub status: String,
    pub assignees: Vec<String>,
    pub fields: Vec<TicketField>,
    /// Markdown, or the tracker's own markup when it has no rich form.
    pub description: String,
    pub comments: Vec<TicketComment>,
    /// All comments the tracker holds, which may be more than `comments`.
    pub comment_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<TicketLink>,
    pub children: Vec<TicketLink>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TicketField {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TicketComment {
    pub author: String,
    pub at: String,
    pub body: String,
}

/// Another ticket this one points at. An empty `id` cannot be opened, as a project's draft item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TicketLink {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repo: String,
    pub title: String,
    pub status: String,
}
