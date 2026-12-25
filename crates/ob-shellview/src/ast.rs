use std::ops::Range;

use tree_sitter::{Node, Parser, Tree};

use crate::split::Refused;

const MAX_HEREDOC_DEPTH: usize = 8;

pub(crate) struct Script {
    pub(crate) commands: Vec<Vec<String>>,
    pub(crate) refused: Option<Refused>,
    pub(crate) unparsed: bool,
}

fn tree_of(source: &str) -> Option<Tree> {
    let mut parser = Parser::new();

    parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .ok()?;
    parser.parse(source, None)
}

fn text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source.get(node.byte_range()).unwrap_or_default()
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();

    node.children(&mut cursor).collect()
}

fn unquote(word: &str) -> String {
    let mut out = String::new();
    let mut chars = word.chars();
    let mut quote = None;

    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (None, '\'' | '"') => quote = Some(ch),
            (None | Some('"'), '\\') => match chars.next() {
                Some('\n') => {}
                Some(next) => out.push(next),
                None => out.push(ch),
            },
            _ => out.push(ch),
        }
    }

    out
}

fn destinations(redirect: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = redirect.walk();

    redirect
        .children_by_field_name("destination", &mut cursor)
        .collect()
}

fn operand_words<'a>(redirect: Node<'a>, source: &str) -> Vec<Node<'a>> {
    match redirect.kind() {
        "file_redirect" => {
            let reads = text(redirect, source)
                .trim_start_matches(|ch: char| ch.is_ascii_digit())
                .starts_with('<');

            destinations(redirect)
                .into_iter()
                .skip(usize::from(!reads))
                .collect()
        }
        "herestring_redirect" => children(redirect).into_iter().skip(1).collect(),
        "heredoc_redirect" => {
            let mut cursor = redirect.walk();
            let mut out: Vec<_> = redirect
                .children_by_field_name("argument", &mut cursor)
                .collect();

            out.extend(
                children(redirect)
                    .into_iter()
                    .filter(|child| child.kind() == "file_redirect")
                    .flat_map(|child| operand_words(child, source)),
            );
            out
        }
        _ => Vec::new(),
    }
}

fn outer_operands<'a>(command: Node<'a>, source: &str) -> Vec<Node<'a>> {
    let mut out = Vec::new();
    let mut node = command;

    while let Some(parent) = node.parent() {
        let kids = children(parent);

        match parent.kind() {
            "redirected_statement" if kids.first().is_some_and(|first| first.id() == node.id()) => {
                out.extend(
                    kids.into_iter()
                        .skip(1)
                        .flat_map(|redirect| operand_words(redirect, source)),
                );
            }
            "pipeline" | "list" | "negated_command"
                if kids.last().is_some_and(|last| last.id() == node.id()) => {}
            _ => break,
        }

        node = parent;
    }

    out
}

fn word_of(node: Node<'_>, source: &str) -> String {
    if matches!(node.kind(), "command_substitution" | "process_substitution") {
        text(node, source).to_owned()
    } else {
        unquote(text(node, source))
    }
}

fn words_of(node: Node<'_>, source: &str) -> Vec<String> {
    match node.kind() {
        "command" | "declaration_command" | "unset_command" => {
            let mut words: Vec<_> = children(node)
                .into_iter()
                .flat_map(|child| {
                    if child.kind().ends_with("_redirect") {
                        operand_words(child, source)
                    } else {
                        vec![child]
                    }
                })
                .collect();

            words.extend(outer_operands(node, source));
            words.sort_by_key(Node::start_byte);
            words
                .into_iter()
                .map(|word| word_of(word, source))
                .collect()
        }
        "test_command" => text(node, source).split_whitespace().map(unquote).collect(),
        "variable_assignment" => {
            let lone = node.parent().is_none_or(|parent| {
                !matches!(
                    parent.kind(),
                    "command" | "declaration_command" | "variable_assignments"
                )
            });

            if lone {
                vec![word_of(node, source)]
            } else {
                Vec::new()
            }
        }
        "variable_assignments" => children(node)
            .into_iter()
            .map(|child| word_of(child, source))
            .collect(),
        _ => Vec::new(),
    }
}

fn redirect_refusal(node: Node<'_>, source: &str) -> Option<Refused> {
    let raw = text(node, source).trim_start_matches(|ch: char| ch.is_ascii_digit());

    if raw.starts_with("<>") {
        return Some(Refused::Redirection);
    }

    if raw.starts_with('<') {
        return None;
    }

    let target = node
        .child_by_field_name("destination")
        .map_or("", |found| text(found, source));
    let descriptor =
        raw.starts_with(">&") && !target.is_empty() && target.chars().all(|ch| ch.is_ascii_digit());

    (!descriptor && target != "/dev/null").then_some(Refused::FileRedirection)
}

fn refusal(node: Node<'_>, source: &str) -> Option<Refused> {
    match node.kind() {
        "command_substitution" => Some(Refused::CommandSubstitution),
        "process_substitution" => Some(Refused::ProcessSubstitution),
        "file_redirect" => redirect_refusal(node, source),
        "heredoc_redirect" => Some(Refused::Redirection),
        _ => None,
    }
}

pub(crate) struct Heredoc {
    pub(crate) operator: Range<usize>,
    pub(crate) body_rows: Range<usize>,
}

fn heredoc_of(redirect: Node<'_>, source: &str) -> Option<Heredoc> {
    let kids = children(redirect);
    let find = |kind: &str| kids.iter().copied().find(|child| child.kind() == kind);
    let start = find("heredoc_start")?;
    let end = find("heredoc_end")?;
    let delimiter = unquote(text(start, source));
    let line = source.split('\n').nth(end.start_position().row)?;
    let dashed = text(redirect, source).starts_with("<<-");
    let closing = if dashed {
        line.trim_start_matches('\t')
    } else {
        line
    };

    if closing != delimiter {
        return None;
    }

    let mut from = find("heredoc_body").map_or_else(
        || end.start_position().row,
        |body| body.start_position().row,
    );
    let after_operator = start.start_position().row.saturating_add(1);

    let lines: Vec<_> = source.split('\n').collect();

    while from > after_operator
        && lines
            .get(from.saturating_sub(1))
            .is_some_and(|above| above.trim().is_empty())
    {
        from = from.saturating_sub(1);
    }

    Some(Heredoc {
        operator: redirect.start_byte()..start.end_byte(),
        body_rows: from.max(after_operator)..end.start_position().row,
    })
}

fn sound_tree(source: &str) -> Option<Tree> {
    tree_of(source).filter(|tree| !tree.root_node().has_error())
}

pub(crate) fn heredocs(source: &str) -> Option<Vec<Heredoc>> {
    let tree = sound_tree(source)?;
    let mut out = Vec::new();
    let mut pending = vec![tree.root_node()];

    while let Some(node) = pending.pop() {
        if node.kind() == "heredoc_redirect" {
            out.push(heredoc_of(node, source)?);
        }

        if node.kind() != "heredoc_body" {
            pending.extend(children(node).into_iter().rev());
        }
    }

    Some(out)
}

pub(crate) struct Quoted {
    pub(crate) span: Range<usize>,
    pub(crate) command: Option<(String, usize)>,
}

fn command_of(node: Node<'_>, source: &str) -> Option<(String, usize)> {
    let mut at = node;

    while let Some(parent) = at.parent() {
        match parent.kind() {
            "command" => {
                let name = parent.child_by_field_name("name")?;

                return Some((unquote(text(name, source)), parent.end_byte()));
            }
            "command_substitution" | "process_substitution" | "variable_assignment" => {
                return None;
            }
            _ => at = parent,
        }
    }

    None
}

pub(crate) fn quoted(source: &str) -> Option<Vec<Quoted>> {
    let tree = sound_tree(source)?;
    let mut out = Vec::new();
    let mut pending = vec![tree.root_node()];

    while let Some(node) = pending.pop() {
        if matches!(node.kind(), "string" | "raw_string") {
            out.push(Quoted {
                span: node.byte_range(),
                command: command_of(node, source),
            });
        }

        pending.extend(children(node).into_iter().rev());
    }

    Some(out)
}

fn walk(source: &str, depth: usize, script: &mut Script) {
    let Some(tree) = tree_of(source) else {
        script.unparsed = true;

        return;
    };
    let root = tree.root_node();

    script.unparsed |= root.has_error();

    let mut pending = vec![root];

    while let Some(node) = pending.pop() {
        if let Some(found) = refusal(node, source) {
            script.refused.get_or_insert(found);
        }

        let words = words_of(node, source);

        if !words.is_empty() {
            script.commands.push(words);
        }

        if node.kind() == "heredoc_body" && depth < MAX_HEREDOC_DEPTH {
            walk(text(node, source), depth.saturating_add(1), script);
        }

        pending.extend(children(node).into_iter().rev());
    }
}

pub(crate) fn parse(source: &str) -> Script {
    let mut script = Script {
        commands: Vec::new(),
        refused: None,
        unparsed: false,
    };

    walk(source, 0, &mut script);

    script
}
