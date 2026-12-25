use std::path::Path;

use ob_fs::is_read_only;

use crate::view::plain_text;

const NOTE: &str = "the root config.yml is read-only, so a proposal cannot be written to it. Ask for the change in the source that generates the file (the OS or dotfiles configuration)";

pub(crate) fn note(config_file: &Path) -> Option<&'static str> {
    is_read_only(config_file).then_some(NOTE)
}

pub(crate) fn advice(config_file: &Path, diff: Option<&str>) -> Option<String> {
    note(config_file).map(|note| {
        diff.map_or_else(
            || note.to_owned(),
            |diff| format!("{note}. The change to make there:\n{}", plain_text(diff)),
        )
    })
}
