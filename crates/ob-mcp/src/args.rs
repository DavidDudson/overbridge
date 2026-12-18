//! A tool call's arguments: the argv they become, the schema text and the error messages naming a working call.
//!
//! Mirrors `toArgv`, `describeParam`, `exampleText`, `failureText` and `softFailure` of the removed `src/native-tools.ts`.

use crate::js;
use crate::json::{Json, insert_pair};
use crate::table::{Flag, FlagType, Positional, Scope, Spec, Table};

/// The prefix of Claude's name for a tool.
pub(crate) const MCP_PREFIX: &str = "mcp__overbridge__";

/// What an argument accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    String,
    Id,
    Number,
    Boolean,
    List,
}

impl Kind {
    /// The type as the schema description words it.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Id => "number or string",
            Self::Number => "number or numeric string",
            Self::Boolean => "boolean",
            Self::List => "array of strings, or one comma-separated string",
        }
    }
}

/// A positional or a flag.
#[derive(Debug, Clone, Copy)]
pub enum Param<'a> {
    Positional(&'a Positional),
    Flag(&'a Flag),
}

impl<'a> Param<'a> {
    #[must_use]
    pub fn name(&self) -> &'a str {
        match self {
            Self::Positional(path) => &path.name,
            Self::Flag(file) => &file.name,
        }
    }

    #[must_use]
    pub fn description(&self) -> &'a str {
        match self {
            Self::Positional(path) => &path.description,
            Self::Flag(file) => &file.description,
        }
    }

    #[must_use]
    pub const fn example(&self) -> Option<&'a Json> {
        match self {
            Self::Positional(path) => path.example.as_ref(),
            Self::Flag(file) => file.example.as_ref(),
        }
    }

    #[must_use]
    pub const fn kind(&self) -> Kind {
        match self {
            Self::Positional(path) if path.shape.rest => Kind::List,
            Self::Positional(path) if path.shape.numeric => Kind::Id,
            Self::Positional(_) => Kind::String,
            Self::Flag(file) => match file.kind {
                FlagType::String if file.numeric => Kind::Id,
                FlagType::String => Kind::String,
                FlagType::Number => Kind::Number,
                FlagType::Boolean => Kind::Boolean,
                FlagType::List => Kind::List,
            },
        }
    }
}

impl Spec {
    /// Positionals, then flags, in the order the tool lists them.
    pub fn params(&self) -> impl Iterator<Item = Param<'_>> {
        self.positionals
            .iter()
            .map(Param::Positional)
            .chain(self.flags.iter().map(Param::Flag))
    }

    /// Whether the tool's scope admits a caller of kind `who`.
    #[must_use]
    pub fn allowed_for(&self, who: crate::server::Who) -> bool {
        match self.scope {
            Scope::Any => true,
            Scope::Workspace => who == crate::server::Who::Workspace,
            Scope::Orchestrator => who == crate::server::Who::Orchestrator,
        }
    }
}

/// A working value for `p`: its own example, else one by name.
#[must_use]
pub fn example_of(table: &Table, path: Param<'_>) -> Option<Json> {
    path.example()
        .or_else(|| table.examples.get(path.name()))
        .cloned()
        .or_else(|| (path.kind() == Kind::Boolean).then_some(Json::Bool(true)))
}

/// The arguments of a working call: every required one and every one with an example of its own.
#[must_use]
pub fn working_call(table: &Table, spec: &Spec) -> Json {
    let mut out = Vec::new();

    for path in spec.params() {
        let required = matches!(path, Param::Positional(query) if query.required);

        if required || path.example().is_some() {
            let value =
                example_of(table, path).unwrap_or_else(|| Json::text(format!("<{}>", path.name())));
            insert_pair(&mut out, String::from(path.name()), value);
        }
    }

    Json::Obj(out)
}

/// A working call as Claude shows it: `mcp__overbridge__history {"by":"commands","hours":24}`.
#[must_use]
pub fn example_text(table: &Table, spec: &Spec) -> String {
    format!(
        "{MCP_PREFIX}{} {}",
        spec.tool,
        working_call(table, spec).stringify()
    )
}

/// An argument's description with its exact type and an example.
pub fn describe_param(table: &Table, path: Param<'_>) -> String {
    let example = example_of(table, path)
        .map_or_else(String::new, |err| format!(", e.g. {}", err.stringify()));

    format!("{} [{}{example}]", path.description(), path.kind().text())
}

/// A received value for an error message.
fn show(val: Option<&Json>) -> String {
    let text = val.map_or_else(|| String::from("undefined"), Json::stringify);
    let cut = if js::utf16_len(&text) > 60 {
        format!("{}...", js::utf16_prefix(&text, 57))
    } else {
        text
    };

    match val {
        Some(Json::Arr(_) | Json::Obj(_)) => cut,
        other => format!("{cut} ({})", other.map_or("undefined", Json::type_name)),
    }
}

/// One word from a string or a number; none for anything else and for a blank string. `keep` leaves a string as sent, else it is trimmed.
fn word_of(val: Option<&Json>, keep: bool) -> Option<String> {
    match val? {
        Json::Str(string) if js::trim(string).is_empty() => None,
        Json::Str(string) => Some(if keep {
            string.clone()
        } else {
            String::from(js::trim(string))
        }),
        Json::Num(count) if count.is_finite() => Some(js::number_to_string(*count)),
        Json::Num(_) | Json::Null | Json::Bool(_) | Json::Arr(_) | Json::Obj(_) => None,
    }
}

/// The words of a list argument: an array, or one string or number, split at commas and spaces. None when an item is no word.
fn words_of(val: &Json) -> Option<Vec<String>> {
    let single = std::slice::from_ref(val);
    let items = match val {
        Json::Arr(items) => items.as_slice(),
        Json::Null | Json::Bool(_) | Json::Num(_) | Json::Str(_) | Json::Obj(_) => single,
    };
    let mut out = Vec::new();

    for item in items {
        match word_of(Some(item), false) {
            Some(work) => out.extend(
                work.split(|ch: char| js::is_space(ch) || ch == ',')
                    .filter(|path| !path.is_empty())
                    .map(String::from),
            ),
            None if matches!(item, Json::Str(_)) => {}
            None => return None,
        }
    }

    Some(out)
}

const fn is_empty_value(val: Option<&Json>) -> bool {
    match val {
        None | Some(Json::Null) => true,
        Some(Json::Str(string)) => string.is_empty(),
        Some(Json::Arr(items)) => items.is_empty(),
        Some(_) => false,
    }
}

/// Builds the message for an argument of the wrong shape: its name, what it must be and what was received.
type Bad<'a> = &'a dyn Fn(&str, &str, Option<&Json>) -> ArgError;

/// Why a tool call's arguments do not become a CLI call; each message ends with a working example.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(transparent)]
pub struct ArgError(Box<Fault>);

impl From<Fault> for ArgError {
    fn from(fault: Fault) -> Self {
        Self(Box::new(fault))
    }
}

/// The ways a tool call's arguments fail; boxed in [`ArgError`] so a `Result` stays small.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
enum Fault {
    /// An argument the tool does not take.
    #[error("unknown argument '{extra}': {takes}.{example}")]
    Unknown {
        extra: Box<str>,
        takes: Box<str>,
        example: Box<str>,
    },
    /// A value of the wrong shape.
    #[error("{name} must be {expected}, got {got}.{example}")]
    Shape {
        name: Box<str>,
        expected: Box<str>,
        got: Box<str>,
        example: Box<str>,
    },
    /// A required positional that was not given.
    #[error("missing {name} ({description}).{example}")]
    Missing {
        name: Box<str>,
        description: Box<str>,
        example: Box<str>,
    },
    /// A positional that would read as a flag.
    #[error("{name} must not start with -, got {got}.{example}")]
    Dash {
        name: Box<str>,
        got: Box<str>,
        example: Box<str>,
    },
}

/// Add one flag to §argv§: nothing for an absent or false one, an error for one of the wrong shape.
fn push_flag(
    file: &Flag,
    val: Option<&Json>,
    argv: &mut Vec<String>,
    bad: Bad<'_>,
) -> Result<(), ArgError> {
    if matches!(val, None | Some(Json::Null | Json::Bool(false)))
        || val.and_then(Json::as_str) == Some("")
    {
        return Ok(());
    }

    match file.kind {
        FlagType::Boolean => {
            if val.and_then(Json::as_str) == Some("false") {
                return Ok(());
            }

            if !(matches!(val, Some(Json::Bool(true)))
                || val.and_then(Json::as_str) == Some("true"))
            {
                return Err(bad(&file.name, "true or false", val));
            }

            argv.push(format!("--{}", file.name));
        }
        FlagType::List => {
            let Some(words) = val.and_then(words_of) else {
                return Err(bad(&file.name, Kind::List.text(), val));
            };

            if !words.is_empty() {
                argv.push(format!("--{}", file.name));
                argv.push(words.join(","));
            }
        }
        FlagType::Number => {
            let text = word_of(val, false).map(|work| {
                work.strip_prefix('#')
                    .map_or_else(|| work.clone(), String::from)
            });
            // the CLI reads it with Number(), so ".5" and "1e2" stay accepted; a zero, negative or non-finite one is not a window
            let value = text.as_deref().map_or(f64::NAN, js::parse_number);

            let Some(text) = text.filter(|_| value > 0.0 && value.is_finite()) else {
                let example = file.example.clone().unwrap_or(Json::Num(24.0));
                let expected = format!(
                    "a positive number or numeric string, such as {}",
                    example.stringify()
                );

                return Err(bad(&file.name, &expected, val));
            };

            argv.push(format!("--{}", file.name));
            argv.push(text);
        }
        FlagType::String => {
            let Some(work) = word_of(val, !file.numeric) else {
                return Err(bad(&file.name, "a non-empty string", val));
            };

            argv.push(format!("--{}", file.name));
            argv.push(work);
        }
    }

    Ok(())
}

/// Add one positional to §tail§ (the words after the flags): an error for a missing required one or one of the wrong shape.
fn push_positional(
    path: &Positional,
    val: Option<&Json>,
    tail: &mut Vec<String>,
    bad: Bad<'_>,
    eg: &str,
) -> Result<(), ArgError> {
    let missing = || {
        ArgError::from(Fault::Missing {
            name: path.name.as_str().into(),
            description: path.description.as_str().into(),
            example: eg.into(),
        })
    };

    if is_empty_value(val) {
        return if path.required {
            Err(missing())
        } else {
            Ok(())
        };
    }

    if path.shape.rest {
        let Some(words) = val.and_then(words_of) else {
            let shape = if path.shape.numeric {
                "numbers or strings"
            } else {
                "strings"
            };

            return Err(bad(
                &path.name,
                &format!("an array of {shape}, or one string"),
                val,
            ));
        };

        if path.required && words.is_empty() {
            return Err(missing());
        }

        tail.extend(words);

        return Ok(());
    }

    let Some(work) = word_of(val, path.shape.text || !path.shape.numeric) else {
        let expected = if path.shape.numeric {
            "a number or non-empty string"
        } else {
            "a non-empty string"
        };

        return Err(bad(&path.name, expected, val));
    };

    if path.shape.text {
        tail.push(String::from("--"));
        tail.push(work);
    } else if js::trim_start(&work).starts_with('-') {
        return Err(ArgError::from(Fault::Dash {
            name: path.name.as_str().into(),
            got: Json::Str(work).stringify().into(),
            example: eg.into(),
        }));
    } else {
        tail.push(work);
    }

    Ok(())
}

/// The CLI argv a tool call runs, from §given§ (an object); or a message naming the value, the shape and a working call.
///
/// # Errors
///
/// Returns an `ArgError` naming the bad value, the expected shape and a working call when `given` holds an unknown argument,
/// a value of the wrong type or a missing required argument.
pub fn to_argv(table: &Table, spec: &Spec, given: &Json) -> Result<Vec<String>, ArgError> {
    let known: Vec<&str> = spec.params().map(|path| path.name()).collect();
    let eg = format!(" Example: {}", example_text(table, spec));
    let bad = |name: &str, expected: &str, val: Option<&Json>| {
        ArgError::from(Fault::Shape {
            name: name.into(),
            expected: expected.into(),
            got: show(val).into(),
            example: eg.as_str().into(),
        })
    };

    if let Some(extra) = given
        .keys()
        .find(|key| !known.contains(key) && (*key != "json" || !spec.json))
    {
        let takes = if known.is_empty() {
            format!("{} takes no arguments", spec.tool)
        } else {
            format!("{} takes {}", spec.tool, known.join(", "))
        };

        return Err(ArgError::from(Fault::Unknown {
            extra: (*extra).into(),
            takes: takes.into(),
            example: eg.into(),
        }));
    }

    let mut cmd = spec.cli.clone();
    let mut tail = Vec::new();

    for file in &spec.flags {
        push_flag(file, given.get(&file.name), &mut cmd, &bad)?;
    }

    for path in &spec.positionals {
        push_positional(path, given.get(&path.name), &mut tail, &bad, &eg)?;
    }

    if spec.json {
        cmd.push(String::from("--json"));
    }

    cmd.extend(tail);

    Ok(cmd)
}

/// Words that mark a failure as a usage mistake.
fn is_usage_mistake(text: &str) -> bool {
    let lower = text.to_lowercase();

    [
        "usage", "must be", "must not", "missing", "unknown", "invalid", "required", "needs a",
        "no repo", "expected",
    ]
    .iter()
    .any(|work| lower.contains(work))
}

/// What a call that failed with `text` should tell the model: the message plus a hint and a working call when it was a usage mistake.
#[must_use]
pub fn failure_text(table: &Table, spec: &Spec, text: &str) -> String {
    if js::trim_start(text).starts_with(['[', '{']) {
        return String::from(text);
    }

    let hint = table
        .hints
        .iter()
        .find(|head| head.tool == spec.tool && head.pattern.find(text).is_some())
        .map(|head| head.hint.as_str());
    let mut out = String::from(text);

    if let Some(head) = hint {
        out.push('\n');
        out.push_str(head);
    }

    if is_usage_mistake(text)
        && !hint.is_some_and(|head| head.contains("for example"))
        && !text.contains("Example:")
    {
        out.push_str("\n Example: ");
        out.push_str(&example_text(table, spec));
    }

    out
}

/// Calls that fail for a reason that is an answer: the text to return as a success.
#[must_use]
pub fn soft_failure(spec: &Spec, text: &str) -> Option<String> {
    match spec.tool.as_str() {
        "config_get" if text.contains("is not set") => Some(format!(
            "{text} (an unset key is an answer, not a failure: treat it as absent; config_show lists every resolved key)"
        )),
        // a stopped merge is a result the JSON states, not a failed call
        "sync_main" if is_conflict_json(text) => Some(String::from(text)),
        "whoami" if text.contains("not inside a workspace") => Some(String::from(
            "none: this session is not inside a workspace (it is the orchestrator root). status with all=true lists every workspace.",
        )),
        _ => None,
    }
}

/// `/^\s*\{"status":\s*"conflict"/`.
fn is_conflict_json(text: &str) -> bool {
    js::trim_start(text)
        .strip_prefix("{\"status\":")
        .is_some_and(|rest| js::trim_start(rest).starts_with("\"conflict\""))
}
