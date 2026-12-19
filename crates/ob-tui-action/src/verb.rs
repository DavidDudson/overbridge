//! A verb: the command the daemon runs for an action, and how its arguments become that command.

use serde_json::{Map, Value};

/// The command one action runs: the arguments of `ob`, and the environment the daemon adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The arguments after the program.
    pub argv: Vec<String>,
    /// Extra environment, such as the workspace the command acts for.
    pub env: Vec<(String, String)>,
}

/// An argument that is missing or of the wrong kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ArgError {
    /// The argument is not there.
    #[error("missing argument {0}")]
    Missing(&'static str),
    /// The argument is there but not text.
    #[error("argument {0} must be text")]
    NotText(&'static str),
    /// The argument is not a whole number.
    #[error("argument {0} must be a whole number")]
    NotNumber(&'static str),
    /// A name that must be one word of letters, digits, `.`, `_` or `-`, the way a workspace or a request id is written.
    #[error("argument {0} is not a plain name")]
    NotName(&'static str),
}

/// The arguments of one request.
#[derive(Debug, Clone, Copy)]
pub struct Args<'args>(&'args Map<String, Value>);

impl<'args> Args<'args> {
    /// The arguments of a request.
    #[must_use]
    pub const fn new(map: &'args Map<String, Value>) -> Self {
        Self(map)
    }

    /// Text that may hold anything, such as a note.
    ///
    /// # Errors
    /// When the argument is missing or not text.
    pub fn text(&self, key: &'static str) -> Result<&'args str, ArgError> {
        self.0
            .get(key)
            .ok_or(ArgError::Missing(key))?
            .as_str()
            .ok_or(ArgError::NotText(key))
    }

    /// Text when given; none when the argument is left out.
    ///
    /// # Errors
    /// When the argument is there but not text.
    pub fn maybe_text(&self, key: &'static str) -> Result<Option<&'args str>, ArgError> {
        self.0
            .get(key)
            .filter(|value| !value.is_null())
            .map(|value| value.as_str().ok_or(ArgError::NotText(key)))
            .transpose()
    }

    /// A plain name: it starts with a letter or digit and holds only letters, digits, `.`, `_` and `-`, so it can never read as a flag.
    ///
    /// # Errors
    /// When the argument is missing, not text or not a plain name.
    pub fn name(&self, key: &'static str) -> Result<&'args str, ArgError> {
        let text = self.text(key)?;
        let mut letters = text.chars();
        let plain = letters
            .next()
            .is_some_and(|first| first.is_ascii_alphanumeric())
            && letters.all(|next| next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '-'));

        if plain {
            Ok(text)
        } else {
            Err(ArgError::NotName(key))
        }
    }

    /// A whole number.
    ///
    /// # Errors
    /// When the argument is missing or not a whole number.
    pub fn number(&self, key: &'static str) -> Result<u64, ArgError> {
        self.0
            .get(key)
            .ok_or(ArgError::Missing(key))?
            .as_u64()
            .ok_or(ArgError::NotNumber(key))
    }

    /// Whether a flag argument is set to true; a missing one is false.
    #[must_use]
    pub fn flag(&self, key: &'static str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(false)
    }
}

/// One action the daemon knows.
#[derive(Debug, Clone, Copy)]
pub struct Verb {
    /// The action name, such as `proposal.decide`.
    pub name: &'static str,
    /// Turns the arguments into the command; an error is a refusal before anything runs.
    pub plan: fn(Args<'_>) -> Result<Plan, ArgError>,
}

/// The verb called `name` in `verbs`.
#[must_use]
pub fn find<'table>(verbs: &'table [Verb], name: &str) -> Option<&'table Verb> {
    verbs.iter().find(|verb| verb.name == name)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn args(value: &Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    #[rstest]
    #[case::plain("ws-1.a_b", true)]
    #[case::flag_like("--force", false)]
    #[case::empty("", false)]
    #[case::space("a b", false)]
    #[case::slash("a/b", false)]
    fn a_name_is_one_plain_word(#[case] text: &str, #[case] ok: bool) {
        let map = args(&json!({ "ws": text }));

        assert_eq!(Args::new(&map).name("ws").is_ok(), ok);
    }

    #[test]
    fn arguments_report_what_is_wrong() {
        let map = args(&json!({ "n": "x", "t": 3 }));
        let got = Args::new(&map);

        assert_eq!(
            (
                got.number("n"),
                got.text("t"),
                got.text("gone"),
                got.maybe_text("gone")
            ),
            (
                Err(ArgError::NotNumber("n")),
                Err(ArgError::NotText("t")),
                Err(ArgError::Missing("gone")),
                Ok(None)
            )
        );
    }

    #[test]
    fn a_verb_is_found_by_name() {
        fn plan(_args: Args<'_>) -> Result<Plan, ArgError> {
            let map = Map::new();
            let note = Args::new(&map).maybe_text("note")?;

            Ok(Plan {
                argv: note.into_iter().map(str::to_owned).collect(),
                env: vec![],
            })
        }
        let verbs = [Verb { name: "a.b", plan }];

        assert_eq!(
            (find(&verbs, "a.b").is_some(), find(&verbs, "a").is_some()),
            (true, false)
        );
    }
}
