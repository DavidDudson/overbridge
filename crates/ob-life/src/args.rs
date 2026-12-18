//! The words after a command name, read as Node's strict `parseArgs` reads them: long options only.

use std::collections::BTreeMap;

use crate::failure::Failure;

/// What `parse` found.
#[derive(Debug, Default)]
pub(crate) struct Parsed {
    values: BTreeMap<String, Vec<String>>,
    flags: Vec<String>,
    pub(crate) positionals: Vec<String>,
}

impl Parsed {
    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        self.values
            .get(name)
            .and_then(|all| all.last())
            .map(String::as_str)
    }

    /// Every value the option was given, in order.
    pub(crate) fn all(&self, name: &str) -> &[String] {
        self.values.get(name).map_or(&[], Vec::as_slice)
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
            found.values.insert(name.to_owned(), vec![text.to_owned()]);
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
    let options: Vec<(&str, Option<char>)> = with_value.iter().map(|name| (*name, None)).collect();

    parse_strict_short(words, &options, flags)
}

/// Node's complaint about an option no one declared.
fn unknown(shown: &str) -> Failure {
    Failure::say(format!(
        "Unknown option '{shown}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{shown}\""
    ))
}

/// One option that takes a value, as the command declares it: its long name and its short letter.
type Declared<'declared> = (&'declared str, Option<char>);

/// Record the value of `option`, which was written as `used`, from its `inline` text or the next word.
fn take_value(
    found: &mut Parsed,
    option: Declared<'_>,
    used: &str,
    inline: Option<&str>,
    rest: &mut std::slice::Iter<'_, &str>,
) -> Result<(), Failure> {
    let (long, short) = option;
    let next = if inline.is_some() {
        None
    } else {
        rest.next().copied()
    };
    let text = match (inline, next) {
        (Some(text), _) => text,
        (None, Some(next)) if next.starts_with('-') && next.len() > 1 => {
            let hint = match short {
                Some(letter) if !used.starts_with("--") => {
                    format!("'--{long}=-XYZ' or '-{letter}-XYZ'")
                }
                Some(_) | None => format!("'--{long}=-XYZ'"),
            };

            return Err(Failure::say(format!(
                "Option '{used}' argument is ambiguous.\nDid you forget to specify the option argument for '{used}'?\nTo specify an option argument starting with a dash use {hint}."
            )));
        }
        (None, Some(next)) => next,
        (None, None) => {
            let label = short.map_or_else(
                || format!("--{long}"),
                |letter| format!("-{letter}, --{long}"),
            );

            return Err(Failure::say(format!(
                "Option '{label} <value>' argument missing"
            )));
        }
    };
    found
        .values
        .entry(long.to_owned())
        .or_default()
        .push(text.to_owned());

    Ok(())
}

/// A word that starts with one dash (`-r app`, `-rapp`): the declared option of that letter, else Node's complaint.
fn short_option(
    found: &mut Parsed,
    with_value: &[Declared<'_>],
    short: &str,
    rest: &mut std::slice::Iter<'_, &str>,
) -> Result<(), Failure> {
    let letter = short.chars().next().unwrap_or_default();
    let Some(option) = with_value.iter().find(|(_, own)| *own == Some(letter)) else {
        return Err(match short.split_once('=') {
            Some((name, _inline)) => unknown(name),
            None => unknown(&format!("-{letter}")),
        });
    };
    let attached = short.strip_prefix(letter).unwrap_or_default();

    take_value(
        found,
        *option,
        &format!("-{letter}"),
        (!attached.is_empty()).then_some(attached),
        rest,
    )
}

/// `parse_strict` for options that also have a short name (`-r app`, `-rapp`); an option given again keeps every value, in `Parsed::all`.
pub(crate) fn parse_strict_short(
    words: &[&str],
    with_value: &[Declared<'_>],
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
            match word.strip_prefix('-').filter(|name| !name.is_empty()) {
                Some(short) => short_option(&mut found, with_value, short, &mut rest)?,
                None => found.positionals.push((*word).to_owned()),
            }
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
        } else if let Some(option) = with_value.iter().find(|(known, _)| *known == name) {
            take_value(&mut found, *option, &format!("--{name}"), inline, &mut rest)?;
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
    fn short_options_take_attached_or_separate_values_and_repeat() {
        let options = [("repo", Some('r')), ("agent", None)];
        let found = parse_strict_short(
            &[
                "n", "-r", "a", "-rb", "--repo=c", "--repo", "d", "-r=e", "--agent", "x",
            ],
            &options,
            &[],
        )
        .unwrap();

        assert_eq!(found.all("repo"), ["a", "b", "c", "d", "=e"]);
        assert_eq!(found.value("agent"), Some("x"));
        assert_eq!(found.positionals, ["n"]);
    }

    #[test]
    fn short_option_errors_are_worded_as_node_words_them() {
        let options = [("repo", Some('r'))];

        for (words, want) in [
            (&["-r"][..], "Option '-r, --repo <value>' argument missing"),
            (&["--repo"], "Option '-r, --repo <value>' argument missing"),
            (
                &["-r", "-x"],
                "Option '-r' argument is ambiguous.\nDid you forget to specify the option argument for '-r'?\nTo specify an option argument starting with a dash use '--repo=-XYZ' or '-r-XYZ'.",
            ),
            (
                &["--repo", "-x"],
                "Option '--repo' argument is ambiguous.\nDid you forget to specify the option argument for '--repo'?\nTo specify an option argument starting with a dash use '--repo=-XYZ'.",
            ),
            (
                &["-x"],
                "Unknown option '-x'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"-x\"",
            ),
        ] {
            match parse_strict_short(words, &options, &[]) {
                Err(Failure::Message(text)) => assert_eq!(text, want, "{words:?}"),
                other => panic!("{words:?}: {:?}", other.map(|_| ())),
            }
        }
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
