use std::path::Path;

use ob_fs::is_read_only;

use crate::view::plain_text;

pub(crate) fn note(config_file: &Path, id: &str) -> Option<String> {
    is_read_only(config_file).then(|| {
        let short = id.get(..8).unwrap_or(id);

        format!("the root config.yml is read-only, so a proposal cannot be written to it. Ask for the change in the source that generates the file (the OS or dotfiles configuration), then {}", close_hint(short, ob_proc::next_major()))
    })
}

/// Why no proposal or draft is made of a config that cannot be written.
pub(crate) fn refusal(config_file: &Path, diff: Option<&str>) -> Option<String> {
    is_read_only(config_file).then(|| {
        let why = "the root config.yml is read-only, so nothing was saved. Ask the user to make this change in the source that generates the file (the OS or dotfiles configuration)";

        diff.map_or_else(
            || why.to_owned(),
            |diff| format!("{why}. The change to make there:\n{}", plain_text(diff)),
        )
    })
}

/// How the user closes a proposal they made at the source.
fn close_hint(short: &str, next_major: bool) -> String {
    if next_major {
        return "reject the proposal in the window's Proposals pane (Alt-P)".to_owned();
    }

    format!("close the proposal with `overbridge guard reject {short}`")
}

pub(crate) fn advice(config_file: &Path, id: &str, diff: Option<&str>) -> Option<String> {
    note(config_file, id).map(|note| {
        diff.map_or_else(
            || note.clone(),
            |diff| format!("{note}. The change to make there:\n{}", plain_text(diff)),
        )
    })
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::close_hint;

    #[rstest]
    #[case::terminal(false, "close the proposal with `overbridge guard reject 0123abcd`")]
    #[case::window_only(true, "reject the proposal in the window's Proposals pane (Alt-P)")]
    fn the_close_hint_names_what_the_release_offers(#[case] next_major: bool, #[case] want: &str) {
        assert_eq!(close_hint("0123abcd", next_major), want);
    }
}
