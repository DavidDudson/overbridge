//! The proposals under `<meta>/proposals/<id>.json`: nothing here trusts what is on disk.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::Value;

use crate::failure::Failure;

/// Where a proposal stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Proposed,
    Drafted,
    Applied,
    Rejected,
}

impl Status {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "proposed" => Some(Self::Proposed),
            "drafted" => Some(Self::Drafted),
            "applied" => Some(Self::Applied),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }

    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Drafted => "drafted",
            Self::Applied => "applied",
            Self::Rejected => "rejected",
        }
    }

    /// Still waiting for the user: proposed or drafted.
    pub(crate) const fn is_open(self) -> bool {
        matches!(self, Self::Proposed | Self::Drafted)
    }
}

/// One stored proposal.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Proposal {
    pub(crate) id: String,
    /// The workspace that asked.
    pub(crate) ws: String,
    /// What the agent wants and why, in its words.
    pub(crate) why: String,
    pub(crate) status: Status,
    pub(crate) created_at: f64,
    /// A unified diff of the root config.yml, and the workspace that drafted it.
    pub(crate) patch: Option<String>,
    pub(crate) drafted_by: Option<String>,
}

fn is_id(text: &str) -> bool {
    text.len() == 32
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn text_of(raw: &Value, key: &str) -> Option<String> {
    raw.get(key)?.as_str().map(str::to_owned)
}

/// A stored proposal, or none when the value is not one.
fn parse(raw: &Value) -> Option<Proposal> {
    let object = raw.as_object()?;
    let version = object.get("v")?.as_f64()?;
    let id = text_of(raw, "id").filter(|text| is_id(text))?;

    ((version - 1.0).abs() < f64::EPSILON).then_some(())?;

    Some(Proposal {
        id,
        ws: text_of(raw, "ws")?,
        why: text_of(raw, "why")?,
        status: Status::parse(&text_of(raw, "status")?)?,
        created_at: object
            .get("createdAt")?
            .as_f64()
            .filter(|at| at.is_finite())?,
        patch: text_of(raw, "patch"),
        drafted_by: text_of(raw, "draftedBy"),
    })
}

fn dir_of(meta: &Path) -> std::path::PathBuf {
    meta.join("proposals")
}

fn read(meta: &Path, id: &str) -> Option<Proposal> {
    if !is_id(id) {
        return None;
    }
    let text = fs::read_to_string(dir_of(meta).join(format!("{id}.json"))).ok()?;

    parse(&serde_json::from_str(&text).ok()?)
}

/// Every proposal on disk, oldest first.
pub(crate) fn list(meta: &Path) -> Vec<Proposal> {
    let Ok(entries) = fs::read_dir(dir_of(meta)) else {
        return Vec::new();
    };
    let mut found: Vec<Proposal> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| read(meta, name.strip_suffix(".json")?))
        .collect();

    found.sort_by(|left, right| {
        left.created_at
            .total_cmp(&right.created_at)
            .then_with(|| left.id.cmp(&right.id))
    });

    found
}

/// The root config's text, or the operating system's message for why it cannot be read.
pub(crate) fn read_config(file: &Path) -> Result<String, Failure> {
    fs::read_to_string(file).map_err(|err| {
        Failure::new(if err.kind() == ErrorKind::NotFound {
            format!(
                "ENOENT: no such file or directory, open '{}'",
                file.display()
            )
        } else {
            err.to_string()
        })
    })
}
