//! Markdown as styled screen lines.

use regex::Regex;

use ob_termtext::{clip, text_width};

use super::text::{bold, cyan, dim, strip_control, trim};

/// Words of `text` wrapped to `width` columns; a word longer than the width is broken over rows.
pub(super) fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let limit = width.max(8);
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();

    for word in text
        .split(char::is_whitespace)
        .filter(|word| !word.is_empty())
    {
        let mut rest = word;

        while !rest.is_empty() {
            let piece = clip(rest, limit);
            // a piece is never empty: a character is at most two columns and the limit is at least eight
            rest = rest.get(piece.len()..).unwrap_or_default();

            let joined = text_width(&line)
                .saturating_add(1)
                .saturating_add(text_width(piece));

            if !line.is_empty() && joined > limit {
                out.push(std::mem::take(&mut line));
                piece.clone_into(&mut line);
            } else if line.is_empty() {
                piece.clone_into(&mut line);
            } else {
                line = format!("{line} {piece}");
            }
        }
    }

    if !line.is_empty() {
        out.push(line);
    }

    if out.is_empty() {
        out.push(String::new());
    }

    out
}

/// A heading row: the first two levels in cyan.
fn heading_style(level: usize, row: &str) -> String {
    if level <= 2 {
        cyan(&bold(row))
    } else {
        bold(row)
    }
}

/// A list row: the lead on the first row, blank space of its width on the rest.
fn hang(lead: &str, at: usize, row: &str) -> String {
    if at == 0 {
        format!("{lead}{row}")
    } else {
        format!("{}{row}", " ".repeat(text_width(lead)))
    }
}

/// Markdown as styled screen lines: headings bold, bullets and quotes wrapped with a hanging indent, code blocks and tables kept as they are.
pub(crate) fn render_markdown(text: &str, width: usize) -> Vec<String> {
    let heading = Regex::new(r"^(#{1,6})\s+(.*)$");
    let item = Regex::new(r"^(\s*)([-*]|\d+[.)])\s+(.*)$");
    let (Ok(heading), Ok(item)) = (heading, item) else {
        return Vec::new();
    };
    let flat = text.replace('\r', "").replace('\t', "    ");
    let mut out: Vec<String> = Vec::new();
    let mut fenced = false;

    for raw in flat.split('\n') {
        let stripped = strip_control(raw);
        let line = stripped.trim_end_matches(|letter: char| letter.is_whitespace());

        if trim(line).starts_with("```") {
            fenced = !fenced;
            out.push(dim(line));
            continue;
        }

        if fenced || line.starts_with('|') || line.starts_with("    ") {
            out.push(if fenced { dim(line) } else { line.to_owned() });
            continue;
        }

        if let Some(found) = heading.captures(line) {
            let level = found.get(1).map_or(0, |marks| marks.len());
            out.push(String::new());
            out.extend(
                wrap_text(found.get(2).map_or("", |words| words.as_str()), width)
                    .iter()
                    .map(|row| heading_style(level, row)),
            );
            continue;
        }

        if let Some(found) = item.captures(line) {
            let marker = found.get(2).map_or("", |mark| mark.as_str());
            let bullet = if marker.chars().any(|letter| letter.is_ascii_digit()) {
                marker
            } else {
                "•"
            };
            let indent = found.get(1).map_or("", |space| space.as_str());
            let lead = format!("{indent}{bullet} ");
            let rows = wrap_text(
                found.get(3).map_or("", |words| words.as_str()),
                width.saturating_sub(text_width(&lead)),
            );
            out.extend(
                rows.iter()
                    .enumerate()
                    .map(|(at, row)| hang(&lead, at, row)),
            );
            continue;
        }

        if line.starts_with('>') {
            let after = line.strip_prefix('>').unwrap_or(line);
            let quoted = after.strip_prefix(char::is_whitespace).unwrap_or(after);
            out.extend(
                wrap_text(quoted, width.saturating_sub(2))
                    .iter()
                    .map(|row| dim(&format!("▎ {row}"))),
            );
            continue;
        }

        if trim(line).is_empty() {
            out.push(String::new());
        } else {
            out.extend(wrap_text(line, width));
        }
    }

    out
}
