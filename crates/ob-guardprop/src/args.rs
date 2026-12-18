//! The flags of `guard propose` and `guard draft`, read the way Node's `parseArgs` reads them, errors worded the same.

use crate::failure::Failure;

/// Flags that take the next word as their value, even when it starts with `-`: a unified diff starts with `---`.
const VALUE_FLAGS: [&str; 3] = ["--why", "--patch", "--diff"];

/// What the flags and words of one command say.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Parsed {
    pub(crate) why: Option<String>,
    pub(crate) patch: Option<String>,
    pub(crate) diff: Option<String>,
    pub(crate) words: Vec<String>,
}

/// `--diff <text>` as `--diff=<text>`.
fn joined(args: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(args.len());
    let mut pending: Option<&str> = None;

    let mut only_words = false;

    for arg in args {
        if only_words {
            out.push(arg.clone());
        } else if arg == "--" {
            only_words = true;
            out.push(arg.clone());
        } else if let Some(flag) = pending.take() {
            out.push(format!("{flag}={arg}"));
        } else if let Some(flag) = VALUE_FLAGS.iter().find(|name| **name == arg) {
            pending = Some(flag);
        } else {
            out.push(arg.clone());
        }
    }
    if let Some(flag) = pending {
        out.push(flag.to_owned());
    }

    out
}

fn stray(word: &str) -> Failure {
    Failure::new(format!(
        "Unexpected argument '{word}'. This command does not take positional arguments"
    ))
}

fn set(parsed: &mut Parsed, name: &str, value: String) {
    match name {
        "why" => parsed.why = Some(value),
        "patch" => parsed.patch = Some(value),
        _ => parsed.diff = Some(value),
    }
}

/// One `--name` or `--name=value` word.
fn long_flag(parsed: &mut Parsed, word: &str, allowed: &[&str]) -> Result<(), Failure> {
    let body = word.get(2..).unwrap_or_default();
    let (name, value) = body
        .split_once('=')
        .map_or((body, None), |(name, value)| (name, Some(value)));

    if !allowed.contains(&name) {
        return Err(Failure::new(format!("Unknown option '--{name}'")));
    }
    let Some(value) = value else {
        return Err(Failure::new(format!(
            "Option '--{name} <value>' argument missing"
        )));
    };
    set(parsed, name, value.to_owned());

    Ok(())
}

/// Read `args`: the `allowed` flags (without dashes), and, when `words_ok`, words that are not flags.
pub(crate) fn parse(args: &[String], allowed: &[&str], words_ok: bool) -> Result<Parsed, Failure> {
    let mut parsed = Parsed::default();
    let mut only_words = false;

    for word in joined(args) {
        if only_words || word == "-" || !word.starts_with('-') {
            if !words_ok {
                return Err(stray(&word));
            }
            parsed.words.push(word);
        } else if word == "--" {
            only_words = true;
        } else if word.starts_with("--") {
            long_flag(&mut parsed, &word, allowed)?;
        } else {
            let short: String = word.chars().take(2).collect();

            return Err(Failure::new(format!("Unknown option '{short}'")));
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
    #[case(&["x"], false, "Unexpected argument 'x'. This command does not take positional arguments")]
    #[case(&["-x"], true, "Unknown option '-x'")]
    #[case(&["--nope"], true, "Unknown option '--nope'")]
    #[case(&["--no-why"], true, "Unknown option '--no-why'")]
    #[case(&["--why"], true, "Option '--why <value>' argument missing")]
    #[case(&["--", "--why", "x"], false, "Unexpected argument '--why'. This command does not take positional arguments")]
    fn a_bad_word_is_worded_as_node_words_it(
        #[case] args: &[&str],
        #[case] words_ok: bool,
        #[case] want: &str,
    ) {
        assert_eq!(
            parse(&words(args), &["why", "diff"], words_ok).map_err(|failure| failure.0),
            Err(want.to_owned())
        );
    }

    #[rstest]
    #[case(&["--why=a", "--why=b"], Some("b"), None)]
    #[case(&["--why", "--diff"], Some("--diff"), None)]
    #[case(&["--why=", "--diff=q"], Some(""), Some("q"))]
    #[case(&["--why=a=b"], Some("a=b"), None)]
    fn a_value_is_the_last_one_given(
        #[case] args: &[&str],
        #[case] why: Option<&str>,
        #[case] diff: Option<&str>,
    ) {
        let parsed = parse(&words(args), &["why", "diff"], false).unwrap_or_default();

        assert_eq!((parsed.why.as_deref(), parsed.diff.as_deref()), (why, diff));
    }

    #[test]
    fn words_after_a_double_dash_are_words() {
        let parsed = parse(&words(&["a", "--", "--x", "-"]), &["why"], true).unwrap_or_default();

        assert_eq!(parsed.words, words(&["a", "--x", "-"]));
    }
}
