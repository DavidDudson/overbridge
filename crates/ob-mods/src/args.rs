//! The flags of `mods`, read as Node's `parseArgs` reads them in strict mode.

use crate::fail::{Fail, Res};

/// What `mods` was given.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Parsed {
    pub(crate) name: Option<String>,
    pub(crate) words: Vec<String>,
}

fn unknown(flag: &str) -> Fail {
    Fail(format!(
        "Unknown option '{flag}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', e.g. '-- \"{flag}\"'"
    ))
}

/// Split `rest` into the `--name` value and the positional words.
pub(crate) fn parse(rest: &[String]) -> Res<Parsed> {
    let mut parsed = Parsed::default();
    let mut words = rest.iter();

    while let Some(word) = words.next() {
        if word == "--" {
            parsed.words.extend(words.by_ref().cloned());
        } else if word == "--name" {
            let value = words
                .next()
                .ok_or_else(|| Fail("Option '--name <value>' argument missing".to_owned()))?;

            parsed.name = Some(value.clone());
        } else if let Some(value) = word.strip_prefix("--name=") {
            parsed.name = Some(value.to_owned());
        } else if word.starts_with('-') && word != "-" {
            return Err(unknown(word));
        } else {
            parsed.words.push(word.clone());
        }
    }

    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::parse;
    use pretty_assertions::assert_eq;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn the_name_flag_comes_before_or_after_the_words() {
        let got = parse(&words(&["install", "--name", "x", "src"])).unwrap();

        assert_eq!(
            (got.name.as_deref(), got.words),
            (Some("x"), words(&["install", "src"]))
        );
        assert_eq!(
            parse(&words(&["--name=y", "ls"])).unwrap().name.as_deref(),
            Some("y")
        );
    }

    #[test]
    fn other_flags_and_a_missing_value_are_refused() {
        assert_eq!(
            parse(&words(&["--bad"])).unwrap_err().0,
            "Unknown option '--bad'. To specify a positional argument starting with a '-', place it at the end of the command after '--', e.g. '-- \"--bad\"'"
        );
        assert_eq!(
            parse(&words(&["install", "--name"])).unwrap_err().0,
            "Option '--name <value>' argument missing"
        );
    }
}
