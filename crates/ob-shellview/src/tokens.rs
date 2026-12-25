use tree_sitter::Node;

use crate::ast::{children, sound_tree, text};

const MAX_DEPTH: usize = 8;

pub(crate) struct Token {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) operator: Option<&'static str>,
    comment: bool,
}

fn operator(kind: &str) -> Option<&'static str> {
    match kind {
        "&&" => Some("&&"),
        "||" => Some("||"),
        "|" | "|&" => Some("|"),
        ";" | ";;" | "&" => Some(";"),
        _ => None,
    }
}

fn is_atom(node: Node<'_>, source: &str) -> bool {
    match node.kind() {
        "string"
        | "raw_string"
        | "ansi_c_string"
        | "concatenation"
        | "expansion"
        | "simple_expansion"
        | "command_substitution"
        | "process_substitution"
        | "arithmetic_expansion"
        | "brace_expression"
        | "variable_assignment" => true,
        "file_redirect" | "heredoc_redirect" => !text(node, source).contains(char::is_whitespace),
        _ => node.child_count() == 0,
    }
}

fn opens_redirect(text: &str) -> bool {
    matches!(
        text.trim_start_matches(|ch: char| ch.is_ascii_digit()),
        "<<" | "<<-" | "<<<" | "<" | ">" | ">>" | "&>" | "&>>" | ">&"
    )
}

const fn word(start: usize, end: usize) -> Token {
    Token {
        start,
        end,
        operator: None,
        comment: false,
    }
}

fn fill_gap(out: &mut Vec<Token>, source: &str, to: usize) {
    let mut from = out.last().map_or(0, |last| last.end);
    let gap = source.get(from..to).unwrap_or_default();

    for line in gap.split_inclusive('\n') {
        for found in line.split_whitespace().filter(|found| *found != "\\") {
            let at = line.find(found).unwrap_or_default().saturating_add(from);

            out.push(word(at, at.saturating_add(found.len())));
        }

        from = from.saturating_add(line.len());

        if line.ends_with('\n') && !line.ends_with("\\\n") {
            out.push(Token {
                operator: Some(";"),
                ..word(from.saturating_sub(1), from)
            });
        }
    }
}

fn only_escapes(gap: &str) -> bool {
    let mut chars = gap.chars();

    while let Some(ch) = chars.next() {
        if ch != '\\' || chars.next().is_none() {
            return false;
        }
    }

    !gap.is_empty()
}

fn join_escaped(tokens: Vec<Token>, source: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();

    for token in tokens {
        if let Some(last) = out.last_mut()
            && last.operator.is_none()
            && token.operator.is_none()
            && source.get(last.end..token.start).is_some_and(only_escapes)
        {
            last.end = token.end;
        } else {
            out.push(token);
        }
    }

    out
}

fn push(out: &mut Vec<Token>, source: &str, token: Token) {
    if let Some(last) = out.last_mut()
        && last.end == token.start
        && token.operator.is_none()
        && source.get(last.start..last.end).is_some_and(opens_redirect)
    {
        last.end = token.end;

        return;
    }

    fill_gap(out, source, token.start);
    out.push(token);
}

fn collect(
    source: &str,
    offset: usize,
    depth: usize,
    whole: &str,
    out: &mut Vec<Token>,
) -> Option<()> {
    let tree = sound_tree(source)?;
    let mut pending = vec![tree.root_node()];

    while let Some(node) = pending.pop() {
        let start = offset.saturating_add(node.start_byte());

        if node.kind() == "comment" {
            push(
                out,
                whole,
                Token {
                    start,
                    end: offset.saturating_add(node.end_byte()),
                    operator: None,
                    comment: true,
                },
            );
        } else if node.kind() == "heredoc_body" && depth < MAX_DEPTH {
            collect(
                text(node, source),
                start,
                depth.saturating_add(1),
                whole,
                out,
            )?;
        } else if is_atom(node, source) {
            if node.start_byte() < node.end_byte() && !text(node, source).trim().is_empty() {
                let token = Token {
                    start,
                    end: offset.saturating_add(node.end_byte()),
                    operator: operator(node.kind()),
                    comment: false,
                };

                push(out, whole, token);
            }
        } else {
            pending.extend(children(node).into_iter().rev());
        }
    }

    Some(())
}

pub(crate) fn tokens(source: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();

    collect(source, 0, 0, source, &mut out)?;
    fill_gap(&mut out, source, source.len());
    out.retain(|token| !token.comment);

    Some(join_escaped(out, source))
}

/// `cmd` cut at its operators, trimmed, empty pieces dropped. None when it does not parse.
#[must_use]
pub fn command_pieces(cmd: &str, at_pipes: bool) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    let mut from = 0;

    for token in tokens(cmd)? {
        if token.operator.is_some_and(|found| at_pipes || found != "|") {
            out.push(cmd.get(from..token.start).unwrap_or_default());
            from = token.end;
        }
    }

    out.push(cmd.get(from..).unwrap_or_default());

    Some(
        out.into_iter()
            .map(crate::js::trim)
            .filter(|piece| !piece.is_empty())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use crate::tokenize;

    #[rstest]
    #[case::dash_the_grammar_drops("node - <<E\nE", &["node", "-", "<<E", ";", "E"])]
    #[case::comment("ls #9\nrm x", &["ls", ";", "rm", "x"])]
    #[case::operator_in_quotes("echo 'a | b' | sh", &["echo", "'a | b'", "|", "sh"])]
    #[case::escaped_space_after_expansion("P=$X\\ pw cmd", &["P=$X\\ pw", "cmd"])]
    #[case::brace_expression("echo {1..3}", &["echo", "{1..3}"])]
    #[case::unparsed("a | 'b", &["a", "|", "'b"])]
    fn splits(#[case] cmd: &str, #[case] want: &[&str]) {
        assert_eq!(tokenize(cmd), want);
    }
}
