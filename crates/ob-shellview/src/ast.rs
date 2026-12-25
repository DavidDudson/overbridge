use tree_sitter::{Node, Parser, Tree};

use crate::split::Refused;

const MAX_HEREDOC_DEPTH: usize = 8;

pub(crate) struct Script {
    pub(crate) commands: Vec<Vec<String>>,
    pub(crate) refused: Option<Refused>,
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

fn words_of(node: Node<'_>, source: &str) -> Vec<String> {
    match node.kind() {
        "command" | "declaration_command" | "unset_command" => {
            let own = children(node)
                .into_iter()
                .filter_map(|child| match child.kind() {
                    "file_redirect" => read_target(child, source),
                    "herestring_redirect" => children(child).last().copied(),
                    "command_substitution" | "process_substitution" => None,
                    _ => Some(child),
                });
            let outer = node
                .parent()
                .filter(|parent| parent.kind() == "redirected_statement")
                .map_or_else(Vec::new, children);
            let fed = outer
                .into_iter()
                .filter(|child| child.kind() == "file_redirect")
                .filter_map(|child| read_target(child, source));

            own.chain(fed)
                .map(|child| unquote(text(child, source)))
                .collect()
        }
        "test_command" => text(node, source).split_whitespace().map(unquote).collect(),
        "variable_assignment" | "variable_assignments" => {
            let lone = node.parent().is_none_or(|parent| {
                !matches!(
                    parent.kind(),
                    "command" | "declaration_command" | "variable_assignments"
                )
            });

            if lone {
                text(node, source).split_whitespace().map(unquote).collect()
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

fn read_target<'a>(node: Node<'a>, source: &str) -> Option<Node<'a>> {
    text(node, source)
        .trim_start_matches(|ch: char| ch.is_ascii_digit())
        .starts_with('<')
        .then(|| node.child_by_field_name("destination"))
        .flatten()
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

fn walk(source: &str, depth: usize, script: &mut Script) {
    let Some(tree) = tree_of(source) else {
        script.refused.get_or_insert(Refused::Unparsed);

        return;
    };
    let root = tree.root_node();

    if root.has_error() {
        script.refused.get_or_insert(Refused::Unparsed);
    }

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
    };

    walk(source, 0, &mut script);

    script
}
