//! The words of a call, read the way Node's `parseArgs` read them in the TypeScript command (strict, positionals allowed).

use crate::failure::Failure;

const STRINGS: [&str; 7] = ["items", "pr", "key", "days", "ws", "repo", "source"];

const SWITCHES: [&str; 4] = ["json", "fresh", "open", "full"];

/// Whether `ingest` asks for a read of the PR that skips the cache.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Read {
    #[default]
    Cached,
    Fresh,
}

/// The options these subcommands use and the positional words.
#[derive(Debug, Default)]
pub(crate) struct Words {
    pub(crate) items: Option<String>,
    pub(crate) key: Option<String>,
    pub(crate) days: Option<String>,
    pub(crate) ws: Option<String>,
    pub(crate) repo: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) pr: Option<String>,
    pub(crate) read: Read,
    pub(crate) json: bool,
    pub(crate) open: bool,
    pub(crate) full: bool,
    pub(crate) positionals: Vec<String>,
}

fn unknown(name: &str) -> Failure {
    Failure(format!(
        "Unknown option '{name}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{name}\""
    ))
}

fn missing(name: &str) -> Failure {
    Failure(format!("Option '--{name} <value>' argument missing"))
}

fn ambiguous(name: &str) -> Failure {
    Failure(format!(
        "Option '--{name}' argument is ambiguous.\nDid you forget to specify the option argument for '--{name}'?\nTo specify an option argument starting with a dash use '--{name}=-XYZ'."
    ))
}

pub(crate) fn parse(words: &[String]) -> Result<Words, Failure> {
    parse_with(words, &STRINGS, &SWITCHES)
}

/// As [`parse`], taking only the named options: any other is unknown, as `parseArgs` has it when a command lists fewer.
pub(crate) fn parse_with(
    words: &[String],
    strings: &[&str],
    switches: &[&str],
) -> Result<Words, Failure> {
    let mut found = Words::default();
    let mut rest = words.iter();

    while let Some(word) = rest.next() {
        if word == "--" {
            found.positionals.extend(rest.by_ref().cloned());

            break;
        }
        let Some(body) = word.strip_prefix("--") else {
            if word.len() > 1 && word.starts_with('-') {
                return Err(unknown(word));
            }
            found.positionals.push(word.clone());

            continue;
        };
        let (name, inline) = body
            .split_once('=')
            .map_or((body, None), |(key, value)| (key, Some(value)));

        if switches.contains(&name) {
            if inline.is_some() {
                return Err(Failure(format!(
                    "Option '--{name}' does not take an argument"
                )));
            }

            match name {
                "json" => found.json = true,
                "open" => found.open = true,
                "full" => found.full = true,
                "fresh" => found.read = Read::Fresh,
                _ => {}
            }

            continue;
        }

        if !strings.contains(&name) {
            return Err(unknown(word));
        }
        let value = if let Some(value) = inline {
            value
        } else {
            let next = rest
                .next()
                .map(String::as_str)
                .ok_or_else(|| missing(name))?;

            if next.starts_with('-') {
                return Err(ambiguous(name));
            }
            next
        };

        match name {
            "items" => found.items = Some(value.to_owned()),
            "key" => found.key = Some(value.to_owned()),
            "days" => found.days = Some(value.to_owned()),
            "ws" => found.ws = Some(value.to_owned()),
            "repo" => found.repo = Some(value.to_owned()),
            "source" => found.source = Some(value.to_owned()),
            "pr" => found.pr = Some(value.to_owned()),
            _ => {}
        }
    }

    Ok(found)
}
