use std::cell::OnceCell;
use std::collections::HashMap;
use std::ops::Range;

use tree_sitter::{Node, Parser, Tree};

use crate::split::Refused;

const MAX_HEREDOC_DEPTH: usize = 8;

pub(crate) struct Script {
    pub(crate) commands: Vec<Vec<String>>,
    pub(crate) refused: Option<Refused>,
    pub(crate) unparsed: bool,
    pub(crate) complex: bool,
    pub(crate) odd_redirect: bool,
}

pub(crate) fn tree_of(source: &str) -> Option<Tree> {
    let mut parser = Parser::new();

    parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .ok()?;
    parser.parse(source, None)
}

pub(crate) fn text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source.get(node.byte_range()).unwrap_or_default()
}

pub(crate) fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();

    node.children(&mut cursor).collect()
}

/// Where a node sits under its parent.
#[derive(Clone, Copy)]
struct Above<'a> {
    parent: Node<'a>,
    first: bool,
    last: bool,
}

/// Every node's parent, from one walk of the tree: `Node::parent` re-descends from the root on each call, which costs the square
/// of a long command's length.
struct Links<'a>(HashMap<usize, Above<'a>>);

impl<'a> Links<'a> {
    fn of(root: Node<'a>) -> Self {
        let mut out = HashMap::new();
        let mut pending = vec![root];

        while let Some(node) = pending.pop() {
            let kids = children(node);
            let end = kids.len().saturating_sub(1);

            for (index, child) in kids.iter().enumerate() {
                out.insert(
                    child.id(),
                    Above {
                        parent: node,
                        first: index == 0,
                        last: index == end,
                    },
                );
            }

            pending.extend(kids);
        }

        Self(out)
    }

    fn above(&self, node: Node<'_>) -> Option<Above<'a>> {
        self.0.get(&node.id()).copied()
    }

    fn parent(&self, node: Node<'_>) -> Option<Node<'a>> {
        self.above(node).map(|above| above.parent)
    }
}

pub(crate) fn unquote(word: &str) -> String {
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

fn outer_operands<'a>(command: Node<'a>, links: &Links<'a>, source: &str) -> Vec<Node<'a>> {
    let mut out = Vec::new();
    let mut node = command;

    while let Some(above) = links.above(node) {
        match above.parent.kind() {
            "redirected_statement" if above.first => {
                out.extend(
                    children(above.parent)
                        .into_iter()
                        .skip(1)
                        .flat_map(|redirect| operand_words(redirect, source)),
                );
            }
            "pipeline" | "list" | "negated_command" if above.last => {}
            _ => break,
        }

        node = above.parent;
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

fn words_of<'a>(node: Node<'a>, links: &Links<'a>, source: &str) -> Vec<String> {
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

            words.extend(outer_operands(node, links, source));
            words.sort_by_key(Node::start_byte);
            words
                .into_iter()
                .map(|word| word_of(word, source))
                .collect()
        }
        "test_command" => text(node, source).split_whitespace().map(unquote).collect(),
        "variable_assignment" => {
            let lone = links.parent(node).is_none_or(|parent| {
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

    // bash ends a body at the first delimiter line, which tree-sitter can read past.
    let closes = |row: &str| {
        if dashed {
            row.trim_start_matches('\t') == delimiter
        } else {
            row == delimiter
        }
    };
    let rows = source
        .split('\n')
        .take(end.start_position().row)
        .skip(start.start_position().row.saturating_add(1));

    if closing != delimiter || rows.into_iter().any(closes) {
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

const SIMPLE_KINDS: [&str; 19] = [
    "program",
    "list",
    "pipeline",
    "command",
    "command_name",
    "word",
    "string",
    "string_content",
    "raw_string",
    "number",
    "concatenation",
    "redirected_statement",
    "file_redirect",
    "file_descriptor",
    "comment",
    "simple_expansion",
    "variable_name",
    "variable_assignment",
    "expansion",
];

const SPANS_LINES: [&str; 23] = [
    "program",
    "list",
    "pipeline",
    "subshell",
    "compound_statement",
    "redirected_statement",
    "heredoc_redirect",
    "heredoc_body",
    "string",
    "array",
    "command_substitution",
    "process_substitution",
    "if_statement",
    "elif_clause",
    "else_clause",
    "for_statement",
    "c_style_for_statement",
    "while_statement",
    "do_group",
    "case_statement",
    "case_item",
    "function_definition",
    "negated_command",
];

fn is_simple(node: Node<'_>, links: &Links<'_>, source: &str) -> bool {
    match node.kind() {
        "expansion" => children(node)
            .iter()
            .all(|child| matches!(child.kind(), "${" | "variable_name" | "}")),
        "variable_name" | "special_variable_name" => true,
        "file_redirect" => {
            let leading = links
                .parent(node)
                .is_some_and(|parent| parent.kind() == "command");
            let many = text(node, source).contains('<') && destinations(node).len() > 1;

            !leading && !many
        }
        kind => SIMPLE_KINDS.contains(&kind),
    }
}

const fn is_blank(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n')
}

fn ends_in_operator(before: &str) -> bool {
    before
        .strip_suffix(['&', '|', ';'])
        .is_some_and(|head| head.len().saturating_sub(head.trim_end_matches('\\').len()) % 2 == 0)
}

fn continues_a_word(root: Node<'_>, source: &str) -> bool {
    source.match_indices("\\\n").any(|(at, found)| {
        let after = source
            .get(at.saturating_add(found.len())..)
            .unwrap_or_default();
        let before = source.get(..at).unwrap_or_default();
        let escapes = before
            .len()
            .saturating_sub(before.trim_end_matches('\\').len());
        let literal = root
            .descendant_for_byte_range(at, at)
            .is_some_and(|node| node.kind() == "comment" || is_quoted(node.kind()));

        !literal
            && escapes % 2 == 0
            && before.chars().next_back().is_some_and(|last| {
                !is_blank(last)
                    && (!ends_in_operator(before) || after.starts_with(['&', '|', ';', '<', '>']))
            })
    })
}

fn is_quoted(kind: &str) -> bool {
    matches!(
        kind,
        "string" | "string_content" | "raw_string" | "ansi_c_string" | "heredoc_body"
    )
}

fn hides_substitution(node: Node<'_>, source: &str) -> bool {
    if node.kind() != "expansion" {
        return false;
    }

    let raw = text(node, source);
    let inner = substitutions(node);

    ["`", "$(", "<(", ">("]
        .iter()
        .any(|mark| raw.contains(mark))
        && (inner.is_empty() || raw.contains('`'))
}

fn dropped(source: &str, from: usize, to: usize) -> bool {
    let heredoc_follows = source.get(to..).is_some_and(|rest| rest.starts_with("<<"));

    source.get(from..to).is_some_and(|gap| {
        let gap = gap.replace("\\\n", "");
        let left = gap.trim_matches(is_blank);

        !(left.is_empty() || (left == "-" && heredoc_follows))
    })
}

/// Every node with whether it is quoted and its parent's kind.
fn nodes(root: Node<'_>) -> Vec<(Node<'_>, bool, Option<&str>)> {
    let mut out = Vec::new();
    let mut pending = vec![(root, false, None)];

    while let Some((node, quoted, parent)) = pending.pop() {
        out.push((node, quoted, parent));

        let inside = quoted || is_quoted(node.kind());

        pending.extend(
            children(node)
                .into_iter()
                .rev()
                .map(|child| (child, inside, Some(node.kind()))),
        );
    }

    out
}

fn plain_output(redirect: &str) -> bool {
    let target = redirect
        .trim_start_matches(|ch: char| ch.is_ascii_digit())
        .strip_prefix('>')
        .map(|rest| rest.strip_prefix('>').unwrap_or(rest))
        .map(|rest| {
            rest.strip_prefix('&')
                .unwrap_or(rest)
                .trim_start_matches([' ', '\t'])
        });

    target.is_some_and(|rest| {
        let word = rest.split([' ', '\t']).next().unwrap_or_default();

        !word.is_empty()
            && word
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || "_./-".contains(ch))
    })
}

fn leads(node: Node<'_>, source: &str) -> bool {
    node.kind().ends_with("_redirect")
        && source.get(..node.start_byte()).is_some_and(|before| {
            let before = before.trim_end_matches([' ', '\t', '!']);

            before.is_empty() || before.ends_with([';', '&', '|', '(', '{', '\n'])
        })
}

fn regex_in_command(node: Node<'_>, parent: Option<&str>, source: &str) -> bool {
    node.kind() == "regex"
        && parent.is_some_and(|kind| kind != "binary_expression")
        && text(node, source).contains([';', '&', '|', '`', '(', '<', '>'])
}

fn named_descriptor(node: Node<'_>, source: &str) -> bool {
    let name = text(node, source)
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'));
    let redirects = source
        .get(node.end_byte()..)
        .is_some_and(|rest| rest.starts_with(['<', '>']));

    redirects
        && name.is_some_and(|name| {
            !name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
        })
}

fn spaced_expansion(node: Node<'_>) -> bool {
    node.kind() == "simple_expansion"
        && children(node).windows(2).any(|pair| {
            let [dollar, name] = pair else {
                return false;
            };

            dollar.end_byte() != name.start_byte()
        })
}

fn comment_inside_word(node: Node<'_>, source: &str) -> bool {
    node.kind() == "comment"
        && source
            .get(..node.start_byte())
            .and_then(|before| before.chars().next_back())
            .is_some_and(|before| !is_blank(before) && !";&|()<>".contains(before))
}

fn line_swallowed(node: Node<'_>, source: &str) -> bool {
    let kind = node.kind();

    if SPANS_LINES.contains(&kind) || is_quoted(kind) {
        return false;
    }

    let kids = children(node);
    let raw = text(node, source);

    if kids.is_empty() {
        return raw != "\n" && raw.contains('\n');
    }

    kids.windows(2).any(|pair| {
        let [left, right] = pair else {
            return false;
        };

        source
            .get(left.end_byte()..right.start_byte())
            .is_some_and(|gap| gap.replace("\\\n", "").contains('\n'))
    })
}

fn misjoined(root: Node<'_>, source: &str) -> bool {
    if continues_a_word(root, source) {
        return true;
    }

    nodes(root).into_iter().any(|(node, quoted, parent)| {
        hides_substitution(node, source)
            || comment_inside_word(node, source)
            || (!quoted && spaced_expansion(node))
            || (!quoted && regex_in_command(node, parent, source))
            || (!quoted && named_descriptor(node, source))
            || (!quoted && line_swallowed(node, source))
    })
}

fn drops_text(root: Node<'_>, source: &str) -> bool {
    let mut covered = 0;

    for (node, _, _) in nodes(root) {
        if node.child_count() == 0 || is_quoted(node.kind()) {
            if dropped(source, covered, node.start_byte()) {
                return true;
            }

            covered = covered.max(node.end_byte());
        }
    }

    dropped(source, covered, source.len())
}

pub(crate) fn sound_tree(source: &str) -> Option<Tree> {
    tree_of(source).filter(|tree| {
        let root = tree.root_node();

        !root.has_error() && !misjoined(root, source)
    })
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
    pub(crate) command: Option<String>,
    pub(crate) piped: bool,
    pub(crate) substitutions: Vec<Range<usize>>,
}

fn substitutions(node: Node<'_>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut pending = vec![node];

    while let Some(at) = pending.pop() {
        if matches!(at.kind(), "command_substitution" | "process_substitution") {
            out.push(at.byte_range());
        } else {
            pending.extend(children(at).into_iter().rev());
        }
    }

    out
}

/// The command a node sits in, and whether it or anything around it is a function or is piped to code.
#[derive(Clone, Copy)]
struct Within<'a> {
    node: Node<'a>,
    in_function: bool,
    piped: bool,
}

#[derive(Clone, Copy, Default)]
struct Around<'a> {
    command: Option<Within<'a>>,
    in_function: bool,
    piped: bool,
}

impl<'a> Around<'a> {
    fn inside(self, node: Node<'a>, piped: bool) -> Self {
        let in_function = self.in_function || node.kind() == "function_definition";
        let piped = self.piped || piped;
        let command = match node.kind() {
            "command" => Some(Within {
                node,
                in_function,
                piped,
            }),
            "command_substitution" | "process_substitution" | "variable_assignment" => None,
            _ => self.command,
        };

        Self {
            command,
            in_function,
            piped,
        }
    }
}

/// `piped_to_code` reads the line from an operator on. Each quoted string is marked when a node around its command is followed by one it accepts.
pub(crate) fn quoted(source: &str, piped_to_code: impl Fn(&str) -> bool) -> Option<Vec<Quoted>> {
    let tree = sound_tree(source)?;
    // many nodes share their next operator, so each is answered once
    let operators: Vec<(usize, OnceCell<bool>)> = source
        .match_indices([';', '&', '|', '\n'])
        .map(|(at, _)| (at, OnceCell::new()))
        .collect();
    let followed = |node: Node<'_>| {
        operators
            .get(operators.partition_point(|(at, _)| *at < node.end_byte()))
            .is_some_and(|(at, known)| {
                *known.get_or_init(|| source.get(*at..).is_some_and(&piped_to_code))
            })
    };
    let mut out = Vec::new();
    let mut pending = vec![(tree.root_node(), Around::default())];

    while let Some((node, around)) = pending.pop() {
        if matches!(node.kind(), "string" | "raw_string") {
            let command = around.command.filter(|found| !found.in_function);

            out.push(Quoted {
                span: node.byte_range(),
                command: command
                    .and_then(|found| found.node.child_by_field_name("name"))
                    .map(|name| unquote(text(name, source))),
                piped: command.is_some_and(|found| found.piped),
                substitutions: substitutions(node),
            });
        }

        if node.child_count() > 0 {
            let inside = around.inside(node, followed(node));

            pending.extend(
                children(node)
                    .into_iter()
                    .rev()
                    .map(|child| (child, inside)),
            );
        }
    }

    Some(out)
}

fn walk(source: &str, depth: usize, script: &mut Script) {
    let Some(tree) = tree_of(source) else {
        script.unparsed = true;

        return;
    };
    let root = tree.root_node();

    script.unparsed |= root.has_error() || misjoined(root, source) || drops_text(root, source);

    let links = Links::of(root);
    let mut pending = vec![root];

    while let Some(node) = pending.pop() {
        script.complex |= node.is_named() && !is_simple(node, &links, source);
        script.odd_redirect |= (leads(node, source)
            || node.kind() == "file_redirect" && !is_simple(node, &links, source))
            && !plain_output(text(node, source));

        if let Some(found) = refusal(node, source) {
            script.refused.get_or_insert(found);
        }

        let words = words_of(node, &links, source);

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
        complex: false,
        odd_redirect: false,
    };

    walk(source, 0, &mut script);

    script
}
