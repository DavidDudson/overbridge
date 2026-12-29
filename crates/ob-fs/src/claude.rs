/// The name Claude Code gives `dir`'s folder under `<config>/projects`: each UTF-16 unit that is not an ASCII letter or digit becomes `-`.
#[must_use]
pub fn claude_project_folder(dir: &str) -> String {
    dir.chars()
        .flat_map(|letter| {
            let kept = letter.is_ascii_alphanumeric();
            std::iter::repeat_n(
                if kept { letter } else { '-' },
                if kept { 1 } else { letter.len_utf16() },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_project_folder_dashes_every_utf16_unit_outside_letters_and_digits() {
        assert_eq!(claude_project_folder("/w/a_b.c/é🎈x"), "-w-a-b-c----x");
    }
}
