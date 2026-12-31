//! Node's strict `parseArgs` over the flags (options with no value) of one command: the words it prints for a bad option, and the values it hands back.

use std::collections::{HashMap, HashSet};

/// What the words held: the options seen and the positional words.
#[derive(Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::partial_pub_fields,
    reason = "options are read through `value` and `has`"
)]
pub struct Parsed {
    seen: HashSet<String>,
    given: HashMap<String, String>,
    pub positionals: Vec<String>,
}

impl Parsed {
    /// The value of the option `name`, when it was given.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&str> {
        self.given.get(name).map(String::as_str)
    }

    /// Whether the option `name` (without dashes) was given.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.seen.contains(name)
    }
}

/// What Node's parser says is wrong, as the message after `overbridge: `.
#[derive(Debug, PartialEq, Eq)]
pub struct ArgError(pub String);

fn unknown(shown: &str) -> ArgError {
    ArgError(format!(
        "Unknown option '{shown}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{shown}\""
    ))
}

/// The word that follows a value option; one that looks like an option is refused (`--keep=-x` passes it).
fn next_value<'a>(name: &str, next: Option<&'a str>) -> Result<&'a str, ArgError> {
    let word =
        next.ok_or_else(|| ArgError(format!("Option '--{name} <value>' argument missing")))?;

    if word.len() > 1 && word.starts_with('-') {
        return Err(ArgError(format!(
            "Option '--{name}' argument is ambiguous.\nDid you forget to specify the option argument for '--{name}'?\nTo specify an option argument starting with a dash use '--{name}=-XYZ'."
        )));
    }

    Ok(word)
}

/// The words after the command parsed against `spec`; the error text follows `overbridge: `.
///
/// # Errors
///
/// An unknown option, or a value option without its value.
pub fn parse(args: &[&str], flags: &[&str], values: &[&str]) -> Result<Parsed, ArgError> {
    let mut found = Parsed::default();
    let mut words = args.iter().copied();

    while let Some(word) = words.next() {
        if word == "--" {
            found.positionals.extend(words.by_ref().map(str::to_owned));
            break;
        }
        let Some(long) = word.strip_prefix("--") else {
            if word.len() > 1 && word.starts_with('-') {
                return Err(unknown(&word.chars().take(2).collect::<String>()));
            }
            found.positionals.push(word.to_owned());
            continue;
        };
        let (name, inline) = long
            .split_once('=')
            .map_or((long, None), |(name, value)| (name, Some(value)));
        if values.contains(&name) {
            let value = match inline {
                Some(value) => value,
                None => next_value(name, words.next())?,
            };

            found.given.insert(name.to_owned(), value.to_owned());
            continue;
        }
        if !flags.contains(&name) {
            return Err(unknown(&format!("--{name}")));
        }

        if inline.is_some() {
            return Err(ArgError(format!(
                "Option '--{name}' does not take an argument"
            )));
        }
        found.seen.insert(name.to_owned());
    }

    Ok(found)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const SPEC: &[&str] = &["web", "edit"];
    const VALUES: &[&str] = &["ws"];

    #[rstest]
    #[case(&["--nope"], "Unknown option '--nope'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--nope\"")]
    #[case(&["-xy"], "Unknown option '-x'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"-x\"")]
    #[case(&["--web=1"], "Option '--web' does not take an argument")]
    #[case(&["--ws"], "Option '--ws <value>' argument missing")]
    #[case(&["--ws", "-x"], "Option '--ws' argument is ambiguous.\nDid you forget to specify the option argument for '--ws'?\nTo specify an option argument starting with a dash use '--ws=-XYZ'.")]
    fn a_bad_option_is_worded_as_node_words_it(#[case] args: &[&str], #[case] want: &str) {
        assert_eq!(parse(args, SPEC, VALUES), Err(ArgError(want.to_owned())));
    }

    #[test]
    fn options_and_positionals_are_separated() {
        let found =
            parse(&["a", "--web", "--ws=x", "-", "--", "--b"], SPEC, VALUES).expect("parsed");

        let (web, ws) = (found.has("web"), found.value("ws").map(str::to_owned));

        assert_eq!(
            (web, ws.as_deref(), found.positionals),
            (
                true,
                Some("x"),
                vec!["a".to_owned(), "-".to_owned(), "--b".to_owned()]
            )
        );
    }
}
