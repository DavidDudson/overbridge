fn after_csi(rest: &str) -> Option<&str> {
    let body = rest
        .trim_start_matches(|letter| matches!(letter, '0'..='?'))
        .trim_start_matches(|letter| matches!(letter, ' '..='/'));
    body.strip_prefix(|letter| matches!(letter, '@'..='~'))
}

fn after_string(rest: &str) -> Option<&str> {
    let end = rest.find(['\u{7}', '\u{1b}', '\u{9c}'])?;
    let tail = rest.get(end..)?;
    tail.strip_prefix("\u{1b}\\")
        .or_else(|| tail.strip_prefix(['\u{7}', '\u{9c}']))
}

fn after_escape(rest: &str) -> Option<&str> {
    let mut chars = rest.chars();
    let first = chars.next()?;
    let tail = chars.as_str();
    match first {
        '[' => after_csi(tail),
        ']' | 'P' | 'X' | '^' | '_' => Some(after_string(tail).unwrap_or(tail)),
        ' '..='/' => rest
            .trim_start_matches(|letter| matches!(letter, ' '..='/'))
            .strip_prefix(|letter| matches!(letter, '0'..='~')),
        '0'..='~' => Some(tail),
        _ => None,
    }
}

#[must_use]
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['\u{1b}', '\u{9b}']) {
        let (plain, found) = rest.split_at(at);
        out.push_str(plain);
        let mut chars = found.chars();
        let introducer = chars.next();
        let tail = chars.as_str();
        let after = if introducer == Some('\u{1b}') {
            after_escape(tail)
        } else {
            after_csi(tail)
        };
        rest = after.unwrap_or_else(|| {
            out.extend(introducer);
            tail
        });
    }
    out.push_str(rest);
    out
}

/// [`strip_ansi`] for text about to be redacted.
///
/// An introducer before a lowercase letter, space, quote or another introducer is stray and dropped alone, so a token
/// right after it is not read as part of a sequence.
#[must_use]
pub fn strip_ansi_for_redaction(text: &str) -> String {
    let next = text.chars().skip(1).map(Some).chain([None]);
    let kept: String = text
        .chars()
        .zip(next)
        .filter(|&(letter, next)| {
            !matches!(letter, '\u{1b}' | '\u{9b}')
                || !matches!(
                    next,
                    Some('a'..='z' | ' ' | '"' | '\'' | '\u{1b}' | '\u{9b}')
                )
        })
        .map(|(letter, _)| letter)
        .collect();
    strip_ansi(&kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn escape_sequences_are_removed() {
        let cases = [
            ("plain é text", "plain é text"),
            ("\u{1b}[1m\u{1b}[36mx\u{1b}[0m", "x"),
            ("a\u{1b}[38:2:1:2:3mb\u{1b}[?25lc\u{1b}[2 qd", "abcd"),
            ("a\u{9b}31mb", "ab"),
            ("\u{1b}]8;;https://x.test/1\u{7}link\u{1b}]8;;\u{7}", "link"),
            ("\u{1b}]0;title\u{1b}\\after", "after"),
            ("\u{1b}]0;title\u{9c}after", "after"),
            ("\u{1b}Pq#0\u{1b}\\after", "after"),
            ("\u{1b}(Bx\u{1b}=y\u{1b}7z\u{1b}M", "xyz"),
            ("cut \u{1b}[12", "cut \u{1b}[12"),
            ("open \u{1b}]8;;url", "open 8;;url"),
            ("end\u{1b}", "end\u{1b}"),
            ("a\u{1b}\nb", "a\u{1b}\nb"),
            ("\u{1b}é", "\u{1b}é"),
        ];
        for (text, want) in cases {
            assert_eq!(strip_ansi(text), want, "{text:?}");
        }
    }

    #[test]
    fn redaction_stripping_keeps_the_text_after_a_stray_introducer() {
        let cases = [
            ("\u{1b}ghp", "ghp"),
            ("\u{9b}ghp", "ghp"),
            ("\u{1b}\u{1b}ghp", "ghp"),
            ("\u{1b} ghp", " ghp"),
            ("\u{1b}\"x\"", "\"x\""),
            ("a\u{1b}\u{1b}[31mb", "ab"),
            ("a\u{1b}[38:2:1:2:3mb\u{9b}0mc", "abc"),
        ];
        for (text, want) in cases {
            assert_eq!(strip_ansi_for_redaction(text), want, "{text:?}");
        }
    }
}
