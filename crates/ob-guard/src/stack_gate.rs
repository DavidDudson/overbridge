//! From the next major release `gh stack submit` is refused: `overbridge gh stack submit` runs it behind the ship
//! gate, which needs reads the guard does not make.

use ob_shellview::{Vocabulary, command_invocations};

use crate::gh_write::without_repo;

const REASON: &str = "use `overbridge gh stack submit` (tool `gh_stack_submit`): it checks each layer for review feedback, conflicts, failing checks and undecided findings first. `gh stack push` stays allowed";

fn submits(command: &str, vocabulary: Vocabulary) -> bool {
    command_invocations(command, vocabulary).iter().any(|call| {
        let words: Vec<&str> = without_repo(&call.args)
            .filter(|word| !word.starts_with('-'))
            .take(2)
            .collect();

        call.program == "gh" && words == ["stack", "submit"]
    })
}

pub(crate) fn refusal(command: &str, next_major: bool, vocabulary: Vocabulary) -> Option<String> {
    (next_major && command.contains("submit") && submits(command, vocabulary))
        .then(|| REASON.to_owned())
}

#[cfg(test)]
mod tests {
    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::here(true, "gh stack submit --auto", true)]
    #[case::wrapped(true, "bash -c 'gh stack submit'", true)]
    #[case::stable(false, "gh stack submit", false)]
    #[case::gated(true, "overbridge gh stack submit --auto", false)]
    #[case::pushed(true, "gh stack push", false)]
    #[case::quoted(true, "echo 'gh stack submit'", false)]
    fn only_the_raw_submit_is_refused(
        #[case] next_major: bool,
        #[case] command: &str,
        #[case] refused: bool,
    ) {
        assert_eq!(refusal(command, next_major, WORDS).is_some(), refused);
    }
}
