//! Node's `util.parseArgs` in strict mode with positionals allowed, for the long options this command reads, with its error wording.

/// One long option: its name with the dashes, and whether it takes a value.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Opt {
    pub(crate) name: &'static str,
    pub(crate) value: bool,
}

/// What a command line holds, in the order given.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Parsed {
    values: Vec<(&'static str, String)>,
    flags: Vec<&'static str>,
    pub(crate) positionals: Vec<String>,
}

impl Parsed {
    /// The last value given for `name`.
    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .rev()
            .find(|(found, _)| *found == name)
            .map(|(_, text)| text.as_str())
    }

    /// Whether the flag `name` was given.
    pub(crate) fn flag(&self, name: &str) -> bool {
        self.flags.contains(&name)
    }
}

/// A word that reads as an option, so a value cannot be it.
fn option_like(word: &str) -> bool {
    word.chars().count() > 1 && word.starts_with('-')
}

fn unknown(shown: &str) -> String {
    format!(
        "Unknown option '{shown}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{shown}\""
    )
}

/// Parse `args` against `options`; the message is the one Node throws.
pub(crate) fn parse(args: &[String], options: &[Opt]) -> Result<Parsed, String> {
    let mut out = Parsed::default();
    let mut rest = args.iter();

    while let Some(arg) = rest.next() {
        if arg == "--" {
            out.positionals.extend(rest.by_ref().cloned());

            break;
        }
        let Some(long) = arg.strip_prefix("--") else {
            if option_like(arg) {
                let first: String = arg.chars().take(2).collect();

                return Err(unknown(&first));
            }
            out.positionals.push(arg.clone());

            continue;
        };
        let (name, inline) = long
            .split_once('=')
            .map_or((long, None), |(name, text)| (name, Some(text)));
        let shown = format!("--{name}");
        let Some(opt) = options.iter().find(|opt| opt.name == shown) else {
            return Err(unknown(&shown));
        };

        if !opt.value {
            if inline.is_some() {
                return Err(format!("Option '{}' does not take an argument", opt.name));
            }
            out.flags.push(opt.name);

            continue;
        }
        let text = match inline {
            Some(text) => text.to_owned(),
            None => match rest.next() {
                None => {
                    return Err(format!("Option '{} <value>' argument missing", opt.name));
                }
                Some(next) if option_like(next) => {
                    return Err(format!(
                        "Option '{0}' argument is ambiguous.\nDid you forget to specify the option argument for '{0}'?\nTo specify an option argument starting with a dash use '{0}=-XYZ'.",
                        opt.name
                    ));
                }
                Some(next) => next.clone(),
            },
        };

        out.values.push((opt.name, text));
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const WAIT: [Opt; 2] = [
        Opt {
            name: "--wait",
            value: true,
        },
        Opt {
            name: "--no-wait",
            value: false,
        },
    ];

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn the_last_value_wins_and_words_stay_positional() {
        let parsed = parse(
            &words(&[
                "a",
                "--wait",
                "1",
                "--wait=2",
                "-",
                "--no-wait",
                "--",
                "--x",
            ]),
            &WAIT,
        )
        .unwrap();

        assert_eq!(
            (parsed.value("--wait"), parsed.flag("--no-wait")),
            (Some("2"), true)
        );
        assert_eq!(parsed.positionals, words(&["a", "-", "--x"]));
    }

    #[test]
    fn an_empty_value_is_a_value() {
        assert_eq!(
            parse(&words(&["--wait", ""]), &WAIT)
                .unwrap()
                .value("--wait"),
            Some("")
        );
    }

    #[test]
    fn a_refusal_reads_as_node_words_it() {
        let hint = |shown: &str| {
            format!(
                "Unknown option '{shown}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{shown}\""
            )
        };
        let cases: [(&[&str], String); 6] = [
            (&["--bogus"], hint("--bogus")),
            (&["--bogus=1"], hint("--bogus")),
            (&["-zx"], hint("-z")),
            (&["--wait"], "Option '--wait <value>' argument missing".to_owned()),
            (
                &["--wait", "-1"],
                "Option '--wait' argument is ambiguous.\nDid you forget to specify the option argument for '--wait'?\nTo specify an option argument starting with a dash use '--wait=-XYZ'.".to_owned(),
            ),
            (
                &["--no-wait=1"],
                "Option '--no-wait' does not take an argument".to_owned(),
            ),
        ];

        for (args, want) in cases {
            assert_eq!(parse(&words(args), &WAIT), Err(want), "{args:?}");
        }
    }
}
