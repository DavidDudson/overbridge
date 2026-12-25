use std::path::Path;

use ob_fs::is_read_only;

use crate::view::plain_text;

pub(crate) fn note(config_file: &Path, id: &str) -> Option<String> {
    is_read_only(config_file).then(|| {
        let short = id.get(..8).unwrap_or(id);

        format!("the root config.yml is read-only, so a proposal cannot be written to it. Ask for the change in the source that generates the file (the OS or dotfiles configuration), then close the proposal with `overbridge guard reject {short}`")
    })
}

pub(crate) fn advice(config_file: &Path, id: &str, diff: Option<&str>) -> Option<String> {
    note(config_file, id).map(|note| {
        diff.map_or_else(
            || note.clone(),
            |diff| format!("{note}. The change to make there:\n{}", plain_text(diff)),
        )
    })
}
