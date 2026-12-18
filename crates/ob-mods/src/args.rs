//! The flags and words of `overbridge mods`, read the way Node's `parseArgs` reads them: one string flag, `--name`.

use crate::failure::Failure;

/// What the arguments say.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Parsed {
    pub(crate) name: Option<String>,
    pub(crate) words: Vec<String>,
}

/// An unknown flag, with the hint Node prints when words are allowed.
fn unknown(flag: &str) -> Failure {
    Failure::new(format!(
        "Unknown option '{flag}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{flag}\""
    ))
}

/// Read `args`: `--name <value>` or `--name=<value>` (the last one given wins) and words.
pub(crate) fn parse(args: &[String]) -> Result<Parsed, Failure> {
    let mut parsed = Parsed::default();
    let mut only_words = false;
    let mut words = args.iter();

    while let Some(word) = words.next() {
        if only_words || word == "-" || !word.starts_with('-') {
            parsed.words.push(word.clone());
        } else if word == "--" {
            only_words = true;
        } else if word == "--name" {
            let Some(value) = words.next() else {
                return Err(Failure::new("Option '--name <value>' argument missing"));
            };

            parsed.name = Some(value.clone());
        } else if let Some(value) = word.strip_prefix("--name=") {
            parsed.name = Some(value.to_owned());
        } else if word.starts_with("--") {
            return Err(unknown(word.split('=').next().unwrap_or(word)));
        } else {
            return Err(unknown(&word.chars().take(2).collect::<String>()));
        }
    }

    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::parse;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn words(text: &[&str]) -> Vec<String> {
        text.iter().map(|word| (*word).to_owned()).collect()
    }

    #[rstest]
    #[case(&["--name"], "Option '--name <value>' argument missing")]
    #[case(&["--bogus"], "Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"")]
    #[case(&["--bogus=1"], "Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"")]
    #[case(&["-x"], "Unknown option '-x'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"-x\"")]
    fn a_bad_flag_is_worded_as_bun_words_it(#[case] args: &[&str], #[case] want: &str) {
        assert_eq!(
            parse(&words(args)).map_err(|failure| failure.0),
            Err(want.to_owned())
        );
    }

    #[rstest]
    #[case(&["install", "x", "--name", "a"], Some("a"), &["install", "x"])]
    #[case(&["--name=a", "--name", "b", "x"], Some("b"), &["x"])]
    #[case(&["--name", "--odd", "x"], Some("--odd"), &["x"])]
    #[case(&["--name="], Some(""), &[])]
    #[case(&["a", "--", "--name", "-"], None, &["a", "--name", "-"])]
    fn words_and_the_name_are_split(
        #[case] args: &[&str],
        #[case] name: Option<&str>,
        #[case] rest: &[&str],
    ) {
        let parsed = parse(&words(args)).unwrap_or_default();

        assert_eq!((parsed.name.as_deref(), parsed.words), (name, words(rest)));
    }
}
