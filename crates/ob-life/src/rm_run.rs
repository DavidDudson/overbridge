//! `overbridge rm <name> [--force]` and `rm <name> --background-finish`: parses args for `rm::remove_workspace` or the `rm_finish.rs` worker.

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::review_dismiss::{closing, held_key};
use crate::rm::{RemoveIo, remove_workspace};
use crate::rm_backup::{listed, remove_backed_up};
use crate::rm_finish::finish_removal;
use crate::rm_outcome::ending_now;
use crate::rm_types::RemoveError;

const USAGE: &str = "usage: overbridge rm <name> [--force | --backup <digest> | --local]";

/// `-f`, `-ff`, `-fff`: a short-flag cluster of only the boolean `f`.
fn is_force_cluster(word: &str) -> bool {
    word.strip_prefix('-')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte == b'f'))
}

/// `-f` is `--force`, until a `--`; so is a cluster of nothing but `f` (`-ff`), as Bun's `parseArgs` reads one.
fn long_force(words: &[&str]) -> Vec<String> {
    let mut after = false;

    words
        .iter()
        .map(|word| {
            after = after || *word == "--";

            if !after && is_force_cluster(word) {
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
    let parsed = parse(&refs, &["backup"], &["force", "background-finish", "local"])?;

    let [name] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };

    if parsed.flag("background-finish") {
        return finish_removal(ctx, name);
    }
    if parsed.flag("local") {
        if parsed.flag("force") || parsed.value("backup").is_some() {
            return Err(Failure::say(USAGE));
        }
        let list = listed(ctx.env, name).map_err(|RemoveError::Failed(text)| Failure::say(text))?;
        drop(writeln!(ctx.out, "{list}"));

        return Ok(());
    }
    let cause = match (parsed.value("backup"), parsed.flag("force")) {
        (Some(_), _) => "backup",
        (None, true) => "kill",
        (None, false) => "rm",
    };
    let meta = ctx.env.meta();
    let ending = ending_now(ctx, name, cause);
    let review = held_key(&meta, name);
    let mut io = RemoveIo {
        bots: ctx.bots,
        err: &mut *ctx.err,
        var: ctx.var,
        obd: ctx.obd.map(|api| -> &dyn crate::SessionApi { api }),
        tops: ctx.tops,
    };
    if parsed.value("backup").is_some() && parsed.flag("force") {
        return Err(Failure::say(USAGE));
    }
    closing(&meta, review.as_deref(), || {
        let removed = match parsed.value("backup") {
            Some(seen) => remove_backed_up(ctx.env, name, seen, &mut io),
            None => remove_workspace(ctx.env, name, parsed.flag("force"), &mut io),
        };

        removed.map_err(|RemoveError::Failed(text)| Failure::say(text))
    })?;
    if let Some(ending) = ending {
        // the workspace is gone, so a record that cannot be written fails nothing
        drop(ob_fs::outcome::finish(&meta, name, ending));
    }

    Ok(())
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
    #[case(&["w1", "-ff"], &["w1", "--force"])]
    #[case(&["-fff", "w1", "-f"], &["--force", "w1", "--force"])]
    #[case(&["-fx"], &["-fx"])]
    #[case(&["-"], &["-"])]
    #[case(&["--", "-ff"], &["--", "-ff"])]
    fn a_short_force_is_the_long_one_until_the_separator(
        #[case] words: &[&str],
        #[case] want: &[&str],
    ) {
        assert_eq!(long_force(words), want);
    }
}
