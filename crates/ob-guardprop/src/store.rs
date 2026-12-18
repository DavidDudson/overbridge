//! The proposals under `<meta>/proposals/<id>.json`: nothing here trusts what is on disk.

use std::fs;
use std::io::{ErrorKind, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use ob_fs::i64_from_f64;
use serde::Serialize;
use serde_json::{Number, Value};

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
    pub(crate) decided_at: Option<f64>,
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
        decided_at: object.get("decidedAt").and_then(Value::as_f64),
    })
}

fn dir_of(meta: &Path) -> PathBuf {
    meta.join("proposals")
}

pub(crate) fn read(meta: &Path, id: &str) -> Option<Proposal> {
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

/// A file's text, or the operating system's message for why it cannot be read.
pub(crate) fn read_text(file: &Path) -> Result<String, Failure> {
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

/// The root config's text.
pub(crate) fn read_config(file: &Path) -> Result<String, Failure> {
    read_text(file)
}

/// How many proposals wait for the user.
const OPEN_LIMIT: usize = 20;

/// The longest reason, in UTF-16 units.
const WHY_LIMIT: usize = 2_000;

fn open_ones(meta: &Path) -> Vec<Proposal> {
    list(meta)
        .into_iter()
        .filter(|found| found.status.is_open())
        .collect()
}

/// A number the way JavaScript prints it: a whole value without a fraction.
fn number(value: f64) -> Number {
    if value.fract() == 0.0 && value.abs() < 9.0e15 {
        Number::from(i64_from_f64(value))
    } else {
        Number::from_f64(value).unwrap_or_else(|| Number::from(0))
    }
}

/// A proposal as it is stored: keys in the order the TypeScript store wrote them.
#[derive(Serialize)]
struct Stored<'item> {
    #[serde(rename = "v")]
    version: u8,
    id: &'item str,
    ws: &'item str,
    why: &'item str,
    status: &'static str,
    #[serde(rename = "createdAt")]
    created_at: Number,
    #[serde(skip_serializing_if = "Option::is_none")]
    patch: Option<&'item str>,
    #[serde(rename = "draftedBy", skip_serializing_if = "Option::is_none")]
    drafted_by: Option<&'item str>,
    #[serde(rename = "decidedAt", skip_serializing_if = "Option::is_none")]
    decided_at: Option<Number>,
}

fn failed(err: impl std::fmt::Display) -> Failure {
    Failure::new(err.to_string())
}

/// Save `found` under `<meta>/proposals`, atomically, readable by the owner alone.
pub(crate) fn write(meta: &Path, found: &Proposal) -> Result<(), Failure> {
    let dir = dir_of(meta);
    let stored = Stored {
        version: 1,
        id: &found.id,
        ws: &found.ws,
        why: &found.why,
        status: found.status.word(),
        created_at: number(found.created_at),
        patch: found.patch.as_deref(),
        drafted_by: found.drafted_by.as_deref(),
        decided_at: found.decided_at.map(number),
    };
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(&stored).map_err(failed)?
    );
    let target = dir.join(format!("{}.json", found.id));
    let tmp = dir.join(format!("{}.json.{}.tmp", found.id, std::process::id()));

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(failed)?;
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(failed)?;

    out.write_all(text.as_bytes()).map_err(failed)?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).map_err(failed)?;
    fs::rename(&tmp, &target).map_err(failed)
}

/// `text` without the white space JavaScript's `trim` removes at both ends.
pub(crate) fn trimmed(text: &str) -> &str {
    text.trim_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}')
}

/// Save a new proposal from `ws` and give it back; the message when it may not be made.
pub(crate) fn create(
    meta: &Path,
    ws: &str,
    why: &str,
    now_ms: i64,
    new_id: fn() -> String,
) -> Result<Proposal, Failure> {
    let why = trimmed(why);
    let full = || {
        Failure::new(format!(
            "{OPEN_LIMIT} proposals are already open: the user has to apply or reject some first"
        ))
    };

    if why.is_empty() {
        return Err(Failure::new("say what rule should change and why (--why)"));
    }
    if why.encode_utf16().count() > WHY_LIMIT {
        return Err(Failure::new(format!(
            "the reason is over {WHY_LIMIT} characters"
        )));
    }
    if open_ones(meta).len() >= OPEN_LIMIT {
        return Err(full());
    }
    let made = Proposal {
        id: new_id(),
        ws: ws.to_owned(),
        why: why.to_owned(),
        status: Status::Proposed,
        created_at: ob_fs::f64_from_i64(now_ms),
        patch: None,
        drafted_by: None,
        decided_at: None,
    };

    write(meta, &made)?;
    // no lock: when two proposals raced past the cap, the later one takes its own back
    let open = open_ones(meta);
    let place = open.iter().position(|found| found.id == made.id);

    if open.len() > OPEN_LIMIT && place.is_some_and(|index| index >= OPEN_LIMIT) {
        fs::remove_file(dir_of(meta).join(format!("{}.json", made.id))).unwrap_or_default();

        return Err(full());
    }

    Ok(made)
}

/// 32 random lowercase hex digits.
#[must_use]
pub fn random_id() -> String {
    let mut bytes = [0_u8; 16];

    if getrandom::fill(&mut bytes).is_err() {
        // no entropy source: fall back to the clock and the process, which still gives a unique name
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());

        bytes = (nanos ^ u128::from(std::process::id())).to_be_bytes();
    }

    bytes
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 15])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect()
}
