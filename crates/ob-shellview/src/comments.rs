#[derive(Clone, Copy, PartialEq)]
enum Frame {
    Paren,
    Double,
    Single,
    Ansi,
    Backtick,
}

#[must_use]
pub fn blank_comment_quotes(cmd: &str) -> String {
    let mut out = String::with_capacity(cmd.len());
    let mut frames: Vec<Frame> = Vec::new();
    let mut previous = None;
    let mut comment = false;
    let mut chars = cmd.chars().peekable();

    while let Some(ch) = chars.next() {
        let top = frames.last().copied();
        let ends = ch == '\n' || (ch == '`' && top == Some(Frame::Backtick));

        if comment && !ends {
            out.push(if matches!(ch, '\'' | '"' | '`') { ' ' } else { ch });
            continue;
        }

        comment = false;
        out.push(ch);

        let next = chars.peek().copied();
        let mut escaped = false;

        match (top, ch) {
            (Some(Frame::Single | Frame::Ansi), '\'')
            | (Some(Frame::Double), '"')
            | (Some(Frame::Backtick), '`')
            | (Some(Frame::Paren), ')') => {
                frames.pop();
            }
            (Some(Frame::Single), _) => {}
            (_, '\\') => {
                out.extend(chars.next());
                escaped = true;
            }
            (Some(Frame::Ansi), _) => {}
            (_, '`') => frames.push(Frame::Backtick),
            (_, '$') if next == Some('(') => {
                out.extend(chars.next());
                frames.push(Frame::Paren);
                previous = Some('(');
                continue;
            }
            (Some(Frame::Double), _) => {}
            (_, '$') if next == Some('\'') => {
                out.extend(chars.next());
                frames.push(Frame::Ansi);
            }
            (_, '\'') => frames.push(Frame::Single),
            (_, '"') => frames.push(Frame::Double),
            (_, '(') => frames.push(Frame::Paren),
            (_, '#') => {
                comment = previous.is_none_or(|before: char| {
                    before.is_whitespace() || ";&|()<>`".contains(before)
                });
            }
            _ => {}
        }

        previous = if escaped { Some('\\') } else { Some(ch) };
    }

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::comment("ls # it's\nrm x", "ls # it s\nrm x")]
    #[case::start("#\"\nrm", "# \nrm")]
    #[case::in_quotes("echo 'a # \"' x", "echo 'a # \"' x")]
    #[case::in_substitution("echo \"$(echo \"a # b\")\"", "echo \"$(echo \"a # b\")\"")]
    #[case::in_word("echo a#'b'", "echo a#'b'")]
    #[case::escaped("echo \\#'b'", "echo \\#'b'")]
    #[case::ansi("echo $'a\\' # b' 'c'", "echo $'a\\' # b' 'c'")]
    fn blanks(#[case] cmd: &str, #[case] want: &str) {
        assert_eq!(blank_comment_quotes(cmd), want);
    }
}
