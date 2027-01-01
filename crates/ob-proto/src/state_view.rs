//! The tolerant read view of `state.json`: its workspaces and their claims.
//!
//! Unlike [`crate::state::State`] it reads an old or partial record. A value that is absent reads as none;
//! a value of the wrong shape is a [`StateError`], never a silent none.

use std::fmt;

use serde_json::{Map, Value};

/// Why `state.json` could not be read.
#[derive(Debug)]
pub enum StateError {
    /// The file is there and could not be read.
    Unreadable(std::io::Error),
    /// The text is not JSON.
    Syntax(serde_json::Error),
    /// The top level is not a mapping.
    Root(&'static str),
    /// The value at `at` is not the kind the view reads there.
    Shape {
        at: String,
        found: &'static str,
        wanted: &'static str,
    },
}

impl fmt::Display for StateError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable(why) => write!(out, "state.json: {why}"),
            Self::Syntax(why) => write!(out, "state.json: {why}"),
            Self::Root(found) => write!(out, "state.json: expected a mapping, got {found}"),
            Self::Shape { at, found, wanted } => {
                write!(out, "state.json: {at} is {found}, not {wanted}")
            }
        }
    }
}

impl std::error::Error for StateError {}

/// The state from the result of reading its file; none when there is no file. The caller does the read.
///
/// # Errors
/// The file could not be read, or is not JSON.
pub fn read(text: std::io::Result<String>) -> Result<Option<Value>, StateError> {
    match text {
        Ok(text) => parse(&text).map(Some),
        Err(fault) if fault.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(fault) => Err(StateError::Unreadable(fault)),
    }
}

/// How a message names the kind of `value`.
#[must_use]
pub const fn describe(value: Option<&Value>) -> &'static str {
    match value {
        None => "missing",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "a boolean",
        Some(Value::Number(_)) => "a number",
        Some(Value::String(_)) => "a string",
        Some(Value::Array(_)) => "an array",
        Some(Value::Object(_)) => "an object",
    }
}

/// # Errors
/// `text` is not JSON.
pub fn parse(text: &str) -> Result<Value, StateError> {
    serde_json::from_str(text).map_err(StateError::Syntax)
}

fn mapping(at: impl FnOnce() -> String, value: &Value) -> Result<&Map<String, Value>, StateError> {
    value.as_object().ok_or_else(|| StateError::Shape {
        at: at(),
        found: describe(Some(value)),
        wanted: "a mapping",
    })
}

/// The workspaces of a state, in the order written.
#[derive(Debug, Clone, Copy)]
pub struct Workspaces<'state>(&'state Map<String, Value>);

impl<'state> Workspaces<'state> {
    /// # Errors
    /// `state` or its `workspaces` is not a mapping.
    pub fn of(state: &'state Value) -> Result<Self, StateError> {
        let Some(top) = state.as_object() else {
            return Err(StateError::Root(describe(Some(state))));
        };
        let found = top.get("workspaces");

        found
            .and_then(Value::as_object)
            .map(Self)
            .ok_or_else(|| StateError::Shape {
                at: "workspaces".to_owned(),
                found: describe(found),
                wanted: "a mapping",
            })
    }

    /// The records as written.
    #[must_use]
    pub const fn fields(self) -> &'state Map<String, Value> {
        self.0
    }

    /// Workspace `name`; none when there is no such one or its record is not a mapping.
    #[must_use]
    pub fn find(self, name: &str) -> Option<Record<'state>> {
        self.record(name).ok().flatten()
    }

    /// Every workspace whose record is a mapping.
    pub fn records(self) -> impl Iterator<Item = (&'state str, Record<'state>)> {
        self.0.iter().filter_map(|(name, value)| {
            let fields = value.as_object()?;

            Some((name.as_str(), Record { name, fields }))
        })
    }

    /// Every workspace, in the order written.
    ///
    /// # Errors
    /// A record is not a mapping.
    pub fn all(self) -> Result<Vec<Record<'state>>, StateError> {
        self.0
            .keys()
            .filter_map(|name| self.record(name).transpose())
            .collect()
    }

    /// Refuses any record, claim, branch or PR that has the wrong shape.
    ///
    /// # Errors
    /// The first wrong value, named.
    pub fn check(self) -> Result<(), StateError> {
        self.all()?.into_iter().try_for_each(Record::check)
    }

    /// Workspace `name`; none when there is no such one.
    ///
    /// # Errors
    /// Its record is not a mapping.
    pub fn record(self, name: &str) -> Result<Option<Record<'state>>, StateError> {
        self.0
            .get_key_value(name)
            .map(|(name, value)| {
                let fields = mapping(|| format!("workspaces.{name}"), value)?;

                Ok(Record { name, fields })
            })
            .transpose()
    }
}

/// One workspace's record.
#[derive(Debug, Clone, Copy)]
pub struct Record<'state> {
    name: &'state str,
    fields: &'state Map<String, Value>,
}

impl<'state> Record<'state> {
    /// The record `fields`, already taken out of the state, of workspace `name`.
    #[must_use]
    pub const fn new(name: &'state str, fields: &'state Map<String, Value>) -> Self {
        Self { name, fields }
    }

    /// The record of workspace `name` from its value, for a caller that holds the value on its own.
    ///
    /// # Errors
    /// `value` is not a mapping.
    pub fn of(name: &'state str, value: &'state Value) -> Result<Self, StateError> {
        let fields = mapping(|| format!("workspaces.{name}"), value)?;

        Ok(Self { name, fields })
    }

    /// The record as written.
    #[must_use]
    pub const fn fields(self) -> &'state Map<String, Value> {
        self.fields
    }

    /// The string at `field`; none when absent or not a string.
    #[must_use]
    pub fn text(self, field: &str) -> Option<&'state str> {
        self.fields.get(field).and_then(Value::as_str)
    }

    /// The workspace's name.
    #[must_use]
    pub const fn name(self) -> &'state str {
        self.name
    }

    /// Whether the record writes `field`, whatever its value.
    #[must_use]
    pub fn has(self, field: &str) -> bool {
        self.fields.contains_key(field)
    }

    /// The claimed repo names, a damaged claim's included; none when `repos` is not a mapping.
    #[must_use]
    pub fn repo_names(self) -> Option<Vec<&'state str>> {
        self.fields.get("repos").map_or_else(
            || Some(Vec::new()),
            |repos| Some(repos.as_object()?.keys().map(String::as_str).collect()),
        )
    }

    /// The claims as written, for a rule that reads them whole; none when the record writes no `repos`.
    ///
    /// # Errors
    /// `repos` is not a mapping.
    pub fn repos(self) -> Result<Option<&'state Map<String, Value>>, StateError> {
        let name = self.name;

        self.fields
            .get("repos")
            .map(|repos| mapping(|| format!("workspaces.{name}.repos"), repos))
            .transpose()
    }

    /// Refuses a claim, branch or PR that has the wrong shape.
    ///
    /// # Errors
    /// The first wrong value, named.
    pub fn check(self) -> Result<(), StateError> {
        self.claims()?.into_iter().try_for_each(|claim| {
            claim.branch()?;
            claim.pr()?;

            Ok(())
        })
    }

    /// Every claim, in the order written; empty when the record writes no `repos`.
    ///
    /// # Errors
    /// `repos` or a claim is not a mapping.
    pub fn claims(self) -> Result<Vec<Claim<'state>>, StateError> {
        let name = self.name;
        let Some(repos) = self.fields.get("repos") else {
            return Ok(Vec::new());
        };

        mapping(|| format!("workspaces.{name}.repos"), repos)?
            .iter()
            .map(|(repo, value)| {
                let at = || format!("workspaces.{name}.repos.{repo}");
                let fields = mapping(at, value)?;

                Ok(Claim { name, repo, fields })
            })
            .collect()
    }

    /// The claim of `repo`; none when the workspace holds none.
    ///
    /// # Errors
    /// `repos` or the claim is not a mapping.
    pub fn claim(self, repo: &str) -> Result<Option<Claim<'state>>, StateError> {
        let name = self.name;
        let Some(repos) = self.fields.get("repos") else {
            return Ok(None);
        };

        mapping(|| format!("workspaces.{name}.repos"), repos)?
            .get_key_value(repo)
            .map(|(repo, value)| {
                let at = || format!("workspaces.{name}.repos.{repo}");
                let fields = mapping(at, value)?;

                Ok(Claim { name, repo, fields })
            })
            .transpose()
    }
}

/// One repo's claim.
#[derive(Debug, Clone, Copy)]
pub struct Claim<'state> {
    name: &'state str,
    repo: &'state str,
    fields: &'state Map<String, Value>,
}

impl<'state> Claim<'state> {
    /// The repo claimed.
    #[must_use]
    pub const fn repo(self) -> &'state str {
        self.repo
    }

    /// The claim as written.
    #[must_use]
    pub const fn fields(self) -> &'state Map<String, Value> {
        self.fields
    }

    /// Whether the claim writes `field`, whatever its value.
    #[must_use]
    pub fn has(self, field: &str) -> bool {
        self.fields.contains_key(field)
    }

    /// The claimed branch.
    ///
    /// # Errors
    /// It is not a string.
    pub fn branch(self) -> Result<Option<&'state str>, StateError> {
        self.text("branch")
    }

    /// The branch this one was cut from, when not the default.
    ///
    /// # Errors
    /// It is not a string.
    pub fn base(self) -> Result<Option<&'state str>, StateError> {
        self.text("base")
    }

    /// The recorded PR number.
    ///
    /// # Errors
    /// It is not a non-negative whole number.
    pub fn pr(self) -> Result<Option<u64>, StateError> {
        match self.fields.get("pr") {
            None | Some(Value::Null) => Ok(None),
            found => found
                .and_then(Value::as_u64)
                .map(Some)
                .ok_or_else(|| StateError::Shape {
                    at: format!("workspaces.{}.repos.{}.pr", self.name, self.repo),
                    found: describe(found),
                    wanted: "a PR number",
                }),
        }
    }

    fn text(self, field: &str) -> Result<Option<&'state str>, StateError> {
        match self.fields.get(field) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            found => Err(StateError::Shape {
                at: format!("workspaces.{}.repos.{}.{field}", self.name, self.repo),
                found: describe(found),
                wanted: "a string",
            }),
        }
    }
}
