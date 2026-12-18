//! The words after a command name, read as Node's strict `parseArgs` reads them: long options only.

use std::collections::BTreeMap;

use crate::failure::Failure;

/// What `parse` found.
#[derive(Debug, Default)]
pub(crate) struct Parsed {
    values: BTreeMap<String, String>,
    flags: Vec<String>,
    pub(crate) positionals: Vec<String>,
}

impl Parsed {
    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    pub(crate) fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|flag| flag == name)
    }
}

/// Split `words` into options and positionals. An option this does not know, a short option, a value that is missing or
/// starts with `-`, or a flag given a value is TypeScript's to word: `Failure::Fallback`.
pub(crate) fn parse(
    words: &[&str],
    with_value: &[&str],
    flags: &[&str],
) -> Result<Parsed, Failure> {
    let mut found = Parsed::default();
    let mut rest = words.iter();

    while let Some(word) = rest.next() {
        if *word == "--" {
            found
                .positionals
                .extend(rest.by_ref().map(|left| (*left).to_owned()));
            break;
        }
        let Some(long) = word.strip_prefix("--") else {
            if word.starts_with('-') && word.len() > 1 {
                return Err(Failure::Fallback);
            }
            found.positionals.push((*word).to_owned());
            continue;
        };
        let (name, inline) = long
            .split_once('=')
            .map_or((long, None), |(name, text)| (name, Some(text)));

        if flags.contains(&name) && inline.is_none() {
            found.flags.push(name.to_owned());
        } else if with_value.contains(&name) {
            let text = match inline {
                Some(text) => text,
                None => rest.next().copied().ok_or(Failure::Fallback)?,
            };
            if inline.is_none() && text.starts_with('-') {
                return Err(Failure::Fallback);
            }
            found.values.insert(name.to_owned(), text.to_owned());
        } else {
            return Err(Failure::Fallback);
        }
    }

    Ok(found)
}

/// `parse` for a command that no longer has a TypeScript twin to word the errors: what Node's strict `parseArgs` rejects is worded here as it words it.
pub(crate) fn parse_strict(
    words: &[&str],
    with_value: &[&str],
    flags: &[&str],
) -> Result<Parsed, Failure> {
    let mut found = Parsed::default();
    let mut rest = words.iter();
    let unknown = |shown: &str| {
        Failure::say(format!(
            "Unknown option '{shown}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{shown}\""
        ))
    };

    while let Some(word) = rest.next() {
        if *word == "--" {
            found
                .positionals
                .extend(rest.by_ref().map(|left| (*left).to_owned()));
            break;
        }
        let Some(long) = word.strip_prefix("--") else {
            if let Some(short) = word.strip_prefix('-').filter(|name| !name.is_empty()) {
                return Err(match short.split_once('=') {
                    Some((name, _inline)) => unknown(name),
                    None => unknown(&format!("-{}", short.chars().next().unwrap_or_default())),
                });
            }
            found.positionals.push((*word).to_owned());
            continue;
        };
        let (name, inline) = long
            .split_once('=')
            .map_or((long, None), |(name, text)| (name, Some(text)));

        if flags.contains(&name) {
            if inline.is_some() {
                return Err(Failure::say(format!(
                    "Option '--{name}' does not take an argument"
                )));
            }
            found.flags.push(name.to_owned());
        } else if with_value.contains(&name) {
            let text = match inline {
                Some(text) => text,
                None => match rest.next().copied() {
                    Some(next) if next.starts_with('-') && next.len() > 1 => {
                        return Err(Failure::say(format!(
                            "Option '--{name}' argument is ambiguous.\nDid you forget to specify the option argument for '--{name}'?\nTo specify an option argument starting with a dash use '--{name}=-XYZ'."
                        )));
                    }
                    Some(next) => next,
                    None => {
                        return Err(Failure::say(format!(
                            "Option '--{name} <value>' argument missing"
                        )));
                    }
                },
            };
            found.values.insert(name.to_owned(), text.to_owned());
        } else {
            return Err(unknown(&format!("--{name}")));
        }
    }

    Ok(found)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn options_values_and_positionals_are_split() {
        let found = parse(
            &[
                "app",
                "--ws",
                "u1",
                "--cleanup",
                "--reason=done now",
                "--",
                "--x",
            ],
            &["ws", "reason"],
            &["cleanup"],
        )
        .unwrap();
        assert_eq!(found.value("ws"), Some("u1"));
        assert_eq!(found.value("reason"), Some("done now"));
        assert!(found.flag("cleanup"));
        assert_eq!(found.positionals, ["app", "--x"]);
    }

    #[test]
    fn strict_parse_words_node_errors() {
        for (words, want) in [
            (
                &["--x"][..],
                "Unknown option '--x'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--x\"",
            ),
            (&["--ws"], "Option '--ws <value>' argument missing"),
            (
                &["--ws", "--x"],
                "Option '--ws' argument is ambiguous.\nDid you forget to specify the option argument for '--ws'?\nTo specify an option argument starting with a dash use '--ws=-XYZ'.",
            ),
        ] {
            match parse_strict(words, &["ws"], &[]) {
                Err(Failure::Message(text)) => assert_eq!(text, want),
                other => panic!("{words:?}: {:?}", other.map(|_| ())),
            }
        }
        let found = parse_strict(&["a", "--ws=u1", "--", "--b"], &["ws"], &[]).unwrap();
        assert_eq!(found.value("ws"), Some("u1"));
        assert_eq!(found.positionals, ["a", "--b"]);
    }

    #[test]
    fn what_node_would_reject_falls_back() {
        for words in [
            &["--nope"][..],
            &["-w"],
            &["--ws"],
            &["--ws", "--cleanup"],
            &["--cleanup=yes"],
        ] {
            assert!(
                matches!(parse(words, &["ws"], &["cleanup"]), Err(Failure::Fallback)),
                "{words:?}"
            );
        }
    }
}
