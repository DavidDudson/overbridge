use std::ops::Range;

use ob_units::Bytes;
use tree_sitter::{Node, Parser};

use crate::{Item, Kind, Language};

/// Containers nested deeper than this make the file count as unparsed, which bounds the recursion.
const MAX_DEPTH: usize = 64;

/// One item with what matching compares: its tokens, without its name, comments or trailing commas.
#[derive(Debug, Clone)]
pub(crate) struct Parsed {
    pub(crate) item: Item,
    pub(crate) parent: Option<usize>,
    /// Outside the body, without nested items.
    pub(crate) signature: Vec<String>,
    /// Inside the body, without nested items.
    pub(crate) body: Vec<String>,
    /// The whole item, nested items included.
    pub(crate) full: Vec<String>,
}

pub(crate) fn parse(language: Language, source: &str, limit: Bytes) -> Option<Vec<Parsed>> {
    if Bytes::from(u64::try_from(source.len()).ok()?) > limit {
        return None;
    }
    let mut parser = Parser::new();
    parser.set_language(&language.grammar()).ok()?;
    let tree = parser.parse(source, None)?;
    let root = tree.root_node();
    if root.has_error() {
        return None;
    }
    let mut walk = Walk {
        source,
        out: Vec::new(),
    };
    walk.scope(
        root,
        Place {
            container: "",
            parent: None,
            depth: 0,
        },
    )?;
    Some(walk.out)
}

/// An item node found in a scope, before its tokens are read.
struct Found<'tree> {
    /// The node of this item alone, such as one declarator of several.
    whole: Node<'tree>,
    kind: Kind,
    name: String,
    /// Left out of the tokens, so a rename alone leaves them equal.
    name_nodes: Vec<Node<'tree>>,
    body: Option<Node<'tree>>,
    /// Whose named children may be items too.
    members: Option<Node<'tree>>,
}

/// Where a walk is: the container path, its item and how deep.
#[derive(Clone, Copy)]
struct Place<'a> {
    container: &'a str,
    parent: Option<usize>,
    depth: usize,
}

impl<'a> Place<'a> {
    const fn inside(self, container: &'a str, parent: Option<usize>) -> Self {
        Self {
            container,
            parent,
            depth: self.depth.saturating_add(1),
        }
    }
}

impl<'tree> Found<'tree> {
    /// The other declarators of this item's statement, which are not part of it.
    fn siblings(&self, statement: Node<'tree>) -> Vec<Node<'tree>> {
        if self.whole.kind() != "variable_declarator" {
            return Vec::new();
        }
        children(statement)
            .into_iter()
            .filter(|child| child.kind() == "variable_declarator" && child.id() != self.whole.id())
            .collect()
    }
}

struct Walk<'source> {
    source: &'source str,
    out: Vec<Parsed>,
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}

fn is_prefix(kind: &str) -> bool {
    matches!(kind, "attribute_item" | "decorator")
}

fn is_comment(kind: &str) -> bool {
    matches!(kind, "comment" | "line_comment" | "block_comment")
}

/// Read as one token: their inner gaps are part of the value.
fn is_literal(kind: &str) -> bool {
    matches!(
        kind,
        "string_literal"
            | "raw_string_literal"
            | "char_literal"
            | "string"
            | "template_string"
            | "regex"
    )
}

impl Walk<'_> {
    fn text(&self, node: Node<'_>) -> &str {
        self.source.get(node.byte_range()).unwrap_or_default()
    }

    fn scope(&mut self, scope: Node<'_>, place: Place<'_>) -> Option<()> {
        if place.depth > MAX_DEPTH {
            return None;
        }
        let mut prefix: Vec<Node<'_>> = Vec::new();
        for child in children(scope) {
            if is_prefix(child.kind()) {
                prefix.push(child);
                continue;
            }
            if is_comment(child.kind()) || !child.is_named() {
                continue;
            }
            self.node(child, &prefix, place)?;
            prefix.clear();
        }
        Some(())
    }

    /// `outer` with the attributes before it is the item's span; a wrapper such as `export` is part of it.
    fn node(&mut self, outer: Node<'_>, prefix: &[Node<'_>], place: Place<'_>) -> Option<()> {
        let mut node = outer;
        while matches!(
            node.kind(),
            "export_statement" | "ambient_declaration" | "expression_statement"
        ) {
            let inner = children(node).into_iter().rfind(|child| {
                child.is_named() && !is_prefix(child.kind()) && !is_comment(child.kind())
            });
            let Some(inner) = inner else {
                return Some(());
            };
            node = inner;
        }
        if let Some((name, body)) = self.module(node) {
            let path = join(place.container, &name);
            return self.scope(body, place.inside(&path, place.parent));
        }
        for found in self.found(node, place.parent) {
            let siblings = found.siblings(node);
            let span = if siblings.is_empty() {
                outer
            } else {
                found.whole
            };
            let start = line(prefix.first().unwrap_or(&span).start_position().row);
            let header = found
                .name_nodes
                .first()
                .map_or(start, |name| line(name.start_position().row));
            let mut reader = Tokens {
                source: self.source,
                skip: found
                    .name_nodes
                    .iter()
                    .chain(&siblings)
                    .map(Node::byte_range)
                    .collect(),
                nested: Vec::new(),
                body: found.body.map(|body| body.byte_range()),
                signature: Vec::new(),
                inside: Vec::new(),
                full: Vec::new(),
            };
            if let Some(members) = found.members {
                reader.nested = self.nested(members);
            }
            for part in prefix.iter().chain([&outer]) {
                reader.read(*part);
            }
            let index = self.out.len();
            self.out.push(Parsed {
                item: Item {
                    kind: found.kind,
                    name: found.name.clone(),
                    container: place.container.to_owned(),
                    lines: start..=line(span.end_position().row),
                    header,
                },
                parent: place.parent,
                signature: reader.signature,
                body: reader.inside,
                full: reader.full,
            });
            if let Some(members) = found.members {
                let path = join(place.container, &found.name);
                self.scope(members, place.inside(&path, Some(index)))?;
            }
        }
        Some(())
    }

    /// The spans of the items inside `members`, which the container's own tokens leave out.
    fn nested(&self, members: Node<'_>) -> Vec<Range<usize>> {
        let mut spans = Vec::new();
        let mut prefix: Option<usize> = None;
        for child in children(members) {
            if is_prefix(child.kind()) {
                prefix.get_or_insert_with(|| child.start_byte());
                continue;
            }
            if is_comment(child.kind()) || !child.is_named() {
                continue;
            }
            let start = prefix.take().unwrap_or_else(|| child.start_byte());
            if !self.found(exported(child), Some(0)).is_empty() {
                spans.push(start..child.end_byte());
            }
        }
        spans
    }

    /// A module, namespace, `declare global` or `extern` block: a container that is not itself an item.
    fn module<'tree>(&self, node: Node<'tree>) -> Option<(String, Node<'tree>)> {
        match node.kind() {
            "statement_block" => Some(("global".to_owned(), node)),
            "foreign_mod_item" => Some(("extern".to_owned(), node.child_by_field_name("body")?)),
            "mod_item" | "internal_module" | "module" => {
                let name = self.text(node.child_by_field_name("name")?).to_owned();
                Some((name, node.child_by_field_name("body")?))
            }
            _ => None,
        }
    }

    fn found<'tree>(&self, node: Node<'tree>, parent: Option<usize>) -> Vec<Found<'tree>> {
        if matches!(node.kind(), "lexical_declaration" | "variable_declaration") {
            return children(node)
                .into_iter()
                .filter_map(|declarator| self.bound(declarator, Kind::Function))
                .collect();
        }
        if node.kind() == "public_field_definition" {
            return self.bound(node, Kind::Method).into_iter().collect();
        }
        if node.kind() == "impl_item" {
            return self.implementation(node).into_iter().collect();
        }
        let in_type = parent
            .and_then(|index| self.out.get(index))
            .is_some_and(|parsed| matches!(parsed.item.kind, Kind::Impl | Kind::Trait));
        let (kind, container) = match node.kind() {
            "function_item" | "function_signature_item" if in_type => (Kind::Method, false),
            "function_item"
            | "function_signature_item"
            | "function_declaration"
            | "generator_function_declaration"
            | "function_signature" => (Kind::Function, false),
            "method_definition" | "method_signature" | "abstract_method_signature" => {
                (Kind::Method, false)
            }
            "struct_item" | "union_item" => (Kind::Struct, false),
            "enum_item" | "enum_declaration" => (Kind::Enum, false),
            "trait_item" => (Kind::Trait, true),
            "class_declaration" | "abstract_class_declaration" => (Kind::Class, true),
            "interface_declaration" => (Kind::Interface, false),
            "type_item" | "type_alias_declaration" => (Kind::TypeAlias, false),
            _ => return Vec::new(),
        };
        let Some(name_node) = node.child_by_field_name("name") else {
            return Vec::new();
        };
        let accessor = children(node)
            .into_iter()
            .find(|child| matches!(child.kind(), "get" | "set"));
        let name = accessor.map_or_else(
            || self.text(name_node).to_owned(),
            |accessor| format!("{} {}", accessor.kind(), self.text(name_node)),
        );
        let body = node
            .child_by_field_name("body")
            .or_else(|| node.child_by_field_name("value"));
        vec![Found {
            whole: node,
            kind,
            name,
            name_nodes: vec![name_node],
            body,
            members: body.filter(|_| container),
        }]
    }

    /// `const name = () => {}` and the class field form.
    fn bound<'tree>(&self, node: Node<'tree>, kind: Kind) -> Option<Found<'tree>> {
        let value = node.child_by_field_name("value")?;
        if !matches!(
            value.kind(),
            "arrow_function" | "function_expression" | "generator_function"
        ) {
            return None;
        }
        let name_node = node.child_by_field_name("name")?;
        Some(Found {
            whole: node,
            kind,
            name: self.text(name_node).to_owned(),
            name_nodes: vec![name_node],
            body: value.child_by_field_name("body"),
            members: None,
        })
    }

    fn implementation<'tree>(&self, node: Node<'tree>) -> Option<Found<'tree>> {
        let target = node.child_by_field_name("type")?;
        let body = node.child_by_field_name("body");
        let (name, name_nodes) = node.child_by_field_name("trait").map_or_else(
            || (self.text(target).to_owned(), vec![target]),
            |implemented| {
                let name = format!("{} for {}", self.text(implemented), self.text(target));
                (name, vec![implemented, target])
            },
        );
        Some(Found {
            whole: node,
            kind: Kind::Impl,
            name,
            name_nodes,
            body,
            members: body,
        })
    }
}

const fn line(row: usize) -> usize {
    row.saturating_add(1)
}

fn exported(mut node: Node<'_>) -> Node<'_> {
    while node.kind() == "export_statement" {
        let Some(inner) = node.child_by_field_name("declaration") else {
            break;
        };
        node = inner;
    }
    node
}

fn join(container: &str, name: &str) -> String {
    if container.is_empty() {
        name.to_owned()
    } else {
        format!("{container}::{name}")
    }
}

struct Tokens<'source> {
    source: &'source str,
    skip: Vec<Range<usize>>,
    nested: Vec<Range<usize>>,
    body: Option<Range<usize>>,
    signature: Vec<String>,
    inside: Vec<String>,
    full: Vec<String>,
}

impl Tokens<'_> {
    /// Iterative, so a deeply nested expression cannot overflow the stack.
    fn read(&mut self, root: Node<'_>) {
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            if is_comment(node.kind()) || self.skip.contains(&node.byte_range()) {
                continue;
            }
            if node.child_count() > 0 && !is_literal(node.kind()) {
                let parts = children(node)
                    .into_iter()
                    .filter(|child| !is_separator(node, *child));
                stack.extend(parts.rev());
                continue;
            }
            self.push(node.byte_range());
        }
    }

    fn push(&mut self, range: Range<usize>) {
        let Some(text) = self
            .source
            .get(range.clone())
            .filter(|text| !text.is_empty())
        else {
            return;
        };
        let own = !self.nested.iter().any(|span| span.contains(&range.start));
        let inside = self
            .body
            .as_ref()
            .is_some_and(|body| body.contains(&range.start));
        self.full.push(text.to_owned());
        if own && inside {
            self.inside.push(text.to_owned());
        } else if own {
            self.signature.push(text.to_owned());
        }
    }
}

/// Punctuation whose presence changes nothing: it only separates members or trails a list.
fn is_separator(parent: Node<'_>, child: Node<'_>) -> bool {
    match child.kind() {
        ";" => parent.kind() == "class_body",
        "," => {
            let declarators = matches!(
                parent.kind(),
                "lexical_declaration" | "variable_declaration"
            );
            declarators || is_trailing(child) && !is_single_tuple(parent)
        }
        _ => false,
    }
}

fn is_trailing(comma: Node<'_>) -> bool {
    let mut next = comma.next_sibling();
    while next.is_some_and(|node| is_comment(node.kind())) {
        next = next.and_then(|node| node.next_sibling());
    }
    next.is_some_and(|node| matches!(node.kind(), ")" | "]" | "}" | ">"))
}

/// `(a,)` is not `(a)`.
fn is_single_tuple(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "tuple_expression" | "tuple_type" | "tuple_pattern"
    ) && node.named_child_count() == 1
}
