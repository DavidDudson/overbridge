use std::collections::BTreeMap;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct LineNotes(BTreeMap<usize, String>);

impl LineNotes {
    pub(crate) fn get(&self, row: usize) -> Option<&str> {
        self.0.get(&row).map(String::as_str)
    }

    pub(crate) fn keep(&mut self, row: usize, text: &str) {
        match text.trim() {
            "" => self.discard(row),
            kept => {
                self.0.insert(row, kept.to_owned());
            }
        }
    }

    pub(crate) fn discard(&mut self, row: usize) {
        self.0.remove(&row);
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn above(&self, row: usize) -> usize {
        self.0.range(..row).count()
    }

    pub(crate) fn message(&self, diff: &str) -> Option<String> {
        let names = line_names(diff);
        let parts: Vec<String> = self
            .0
            .iter()
            .filter_map(|(row, text)| {
                let name = names.get(*row)?.as_ref()?;
                Some(format!("{name}: {text}"))
            })
            .collect();

        (!parts.is_empty()).then(|| parts.join("; "))
    }
}

pub(crate) fn line_names(diff: &str) -> Vec<Option<String>> {
    let mut at: Option<(u64, u64)> = None;

    diff.lines()
        .map(|line| {
            if line.starts_with("@@") {
                at = hunk_start(line);
                return None;
            }
            if line.starts_with("diff --git") {
                at = None;
                return None;
            }
            let (old, new) = at.as_mut()?;
            let (name, took_old, took_new) = match line.chars().next() {
                Some('+') => (format!("line {new}"), 0, 1),
                Some('-') => (format!("removed line {old}"), 1, 0),
                Some(' ') | None => (format!("line {new}"), 1, 1),
                _ => return None,
            };
            *old = old.saturating_add(took_old);
            *new = new.saturating_add(took_new);

            Some(name)
        })
        .collect()
}

fn hunk_start(header: &str) -> Option<(u64, u64)> {
    let mut words = header.split_whitespace().skip(1);
    let mut start = |sign: char| {
        let range = words.next()?.strip_prefix(sign)?;
        range.split(',').next()?.parse::<u64>().ok()
    };

    Some((start('-')?, start('+')?))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const DIFF: &str = "--- a/a.md\n+++ b/a.md\n@@ -4,3 +9,3 @@ title\n same\n-old\n+new\n tail";

    #[rstest]
    #[case::context(3, Some("line 9: x"))]
    #[case::removed(4, Some("removed line 5: x"))]
    #[case::added(5, Some("line 10: x"))]
    #[case::after_both(6, Some("line 11: x"))]
    #[case::file_header(0, None)]
    #[case::hunk_header(2, None)]
    fn a_note_names_the_file_line_of_its_diff_row(
        #[case] row: usize,
        #[case] expected: Option<&str>,
    ) {
        let mut notes = LineNotes::default();
        notes.keep(row, "x");

        assert_eq!(notes.message(DIFF).as_deref(), expected);
    }
}
