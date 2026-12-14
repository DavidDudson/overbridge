//! The column layout of `table()` in `src/commands.ts`.

/// Length in UTF-16 code units, as JavaScript's `padEnd` counts.
fn width(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `header` and `rows` padded to their column widths, two spaces apart, each line trimmed at the end.
pub fn render(header: &[&str], rows: &[Vec<String>]) -> String {
    let all: Vec<Vec<&str>> = std::iter::once(header.to_vec())
        .chain(rows.iter().map(|r| r.iter().map(String::as_str).collect()))
        .collect();
    let widths: Vec<usize> = (0..header.len())
        .map(|i| {
            all.iter()
                .map(|r| r.get(i).map_or(0, |c| width(c)))
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut out = String::new();

    for row in &all {
        let line: Vec<String> = widths
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let cell = row.get(i).copied().unwrap_or_default();
                format!("{cell}{}", " ".repeat(w.saturating_sub(width(cell))))
            })
            .collect();
        out.push_str(line.join("  ").trim_end());
        out.push('\n');
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn columns_pad_to_the_widest_cell_and_lines_are_trimmed() {
        let rows = vec![
            vec!["a".to_owned(), "long".to_owned(), String::new()],
            vec!["bbb".to_owned(), "x".to_owned(), "dirty".to_owned()],
        ];

        assert_eq!(
            render(&["ws", "repo", ""], &rows),
            "ws   repo\na    long\nbbb  x     dirty\n"
        );
    }

    #[test]
    fn no_rows_print_the_header_alone() {
        assert_eq!(render(&["repo", "url"], &[]), "repo  url\n");
    }
}
