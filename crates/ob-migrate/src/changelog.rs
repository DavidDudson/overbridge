//! The user-facing changelog: one Markdown file per feature in `changelog/`, embedded at build time.
//! An entry is new to a user until `migrations.json` records it as seen.

use serde::Deserialize;
use toml::value::Datetime;

/// Every embedded entry as `(id, source)`, the id being the file's stem.
pub const ENTRIES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/changelog.rs"));

/// Where the rendered entries live.
pub const PAGE: &str = "https://daviddudson.github.io/overbridge/changelog/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Added,
    Changed,
    Deprecated,
    Removed,
    Fixed,
    Security,
}

/// The front matter of an entry, in the shape Zola reads it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub title: String,
    /// What changed for the user and why it matters.
    pub description: String,
    pub date: Datetime,
    pub extra: Extra,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Extra {
    pub group: Group,
    #[serde(default)]
    pub breaking: bool,
    /// An image or video under `site/static`.
    pub media: Option<String>,
    /// A page under `site/content`, such as `docs/guides/armada.md`.
    pub docs: Option<String>,
    /// The first release that carries it. Left out, the site build works it out from the tags.
    pub version: Option<String>,
}

/// # Errors
/// What is wrong with the front matter.
pub fn parse(source: &str) -> Result<Entry, String> {
    let front = source
        .strip_prefix("+++\n")
        .and_then(|rest| rest.split_once("\n+++"))
        .map(|(front, _)| front)
        .ok_or("no +++ front matter")?;
    let entry: Entry = toml::from_str(front).map_err(|why| why.to_string())?;
    let blank = entry.title.trim().is_empty() || entry.description.trim().is_empty();

    if blank {
        return Err("title and description must not be empty".to_owned());
    }
    if entry.date.date.is_none() {
        return Err("date must be YYYY-MM-DD".to_owned());
    }

    Ok(entry)
}

/// The lines announcing the entries whose id is not in `seen`, newest first; empty when there are none.
#[must_use]
pub fn news(entries: &[(&str, &str)], seen: &[String]) -> Vec<String> {
    let mut new: Vec<Entry> = entries
        .iter()
        .filter(|(id, _)| !seen.iter().any(|one| one == id))
        // a malformed entry fails the tests, so it never ships
        .filter_map(|(_, source)| parse(source).ok())
        .collect();

    if new.is_empty() {
        return Vec::new();
    }
    new.sort_by_key(|entry| std::cmp::Reverse(entry.date.to_string()));

    std::iter::once("What's new:".to_owned())
        .chain(new.iter().map(|entry| {
            let mark = if entry.extra.breaking {
                "BREAKING: "
            } else {
                ""
            };

            format!("  - {mark}{}", entry.title)
        }))
        .chain(std::iter::once(format!("  {PAGE}")))
        .collect()
}
