//! `overbridge rm <name> [--force]` and `rm <name> --background-finish`: the arguments, then `rm::remove_workspace` or the worker of
//! `rm_finish.rs`.

use crate::Ctx;
use crate::args::parse_strict;
use crate::failure::Failure;
use crate::rm::{RemoveIo, remove_workspace};
use crate::rm_finish::finish_removal;
use crate::rm_types::RemoveError;

const USAGE: &str = "usage: overbridge rm <name> [--force]";

/// `-f` is `--force`, until a `--`.
fn long_force(words: &[&str]) -> Vec<String> {
    let mut after = false;

    words
        .iter()
        .map(|word| {
            after = after || *word == "--";

            if !after && *word == "-f" {
                "--force".to_owned()
            } else {
                (*word).to_owned()
            }
        })
        .collect()
}

/// `overbridge rm`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let long = long_force(words);
    let refs: Vec<&str> = long.iter().map(String::as_str).collect();
    let parsed = parse_strict(&refs, &[], &["force", "background-finish"])?;

    let [name] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };

    if parsed.flag("background-finish") {
        return finish_removal(ctx, name);
    }
    let mut io = RemoveIo {
        err: &mut *ctx.err,
        mux: ctx.mux,
        var: ctx.var,
    };

    remove_workspace(ctx.env, name, parsed.flag("force"), &mut io)
        .map_err(|RemoveError::Failed(text)| Failure::say(text))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::long_force;

    #[rstest]
    #[case(&["w1", "-f"], &["w1", "--force"])]
    #[case(&["-f", "w1", "--force"], &["--force", "w1", "--force"])]
    #[case(&["w1", "--", "-f"], &["w1", "--", "-f"])]
    #[case(&["-ff"], &["-ff"])]
    fn a_short_force_is_the_long_one_until_the_separator(
        #[case] words: &[&str],
        #[case] want: &[&str],
    ) {
        assert_eq!(long_force(words), want);
    }
}
