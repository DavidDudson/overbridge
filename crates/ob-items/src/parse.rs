use std::ops::Range;

use ob_syntax::{ItemRules, Language, Module, Shape};
use ob_units::Bytes;
use tree_sitter::{Node, Parser};

use crate::{Item, Kind};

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

pub(crate) fn parse(language: &Language, source: &str, limit: Bytes) -> Option<Vec<Parsed>> {
    if Bytes::from(u64::try_from(source.len()).ok()?) > limit {
        return None;
    }
    let mut parser = Parser::new();
    parser.set_language(&(language.grammar)()).ok()?;
    let tree = parser.parse(source, None)?;
    let root = tree.root_node();
    if root.has_error() {
        return None;
    }
    let mut walk = Walk {
        rules: language.items,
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
    /// One declarator of a statement that may hold more.
    declarator: bool,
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
        if !self.declarator {
            return Vec::new();
        }
        children(statement)
            .into_iter()
            .filter(|child| child.kind() == self.whole.kind() && child.id() != self.whole.id())
            .collect()
    }
}

struct Walk<'source> {
    rules: &'static ItemRules,
    source: &'source str,
    out: Vec<Parsed>,
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}

/// What the grammar says a node of `kind` holds.
fn shape(rules: &ItemRules, kind: &str) -> Option<Shape> {
    rules
        .shapes
        .iter()
        .find_map(|(node, shape)| (*node == kind).then_some(*shape))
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
            if self.rules.prefixes.contains(&child.kind()) {
                prefix.push(child);
                continue;
            }
            if self.rules.comments.contains(&child.kind()) || !child.is_named() {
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
        while self.rules.wrappers.contains(&node.kind()) {
            let inner = children(node).into_iter().rfind(|child| {
                child.is_named()
                    && !self.rules.prefixes.contains(&child.kind())
                    && !self.rules.comments.contains(&child.kind())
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
                rules: self.rules,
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
                    body: found.body.map(|body| line(body.start_position().row)),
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
            if self.rules.prefixes.contains(&child.kind()) {
                prefix.get_or_insert_with(|| child.start_byte());
                continue;
            }
            if self.rules.comments.contains(&child.kind()) || !child.is_named() {
                continue;
            }
            let start = prefix.take().unwrap_or_else(|| child.start_byte());
            if !self.found(self.exported(child), Some(0)).is_empty() {
                spans.push(start..child.end_byte());
            }
        }
        spans
    }

    fn exported<'tree>(&self, mut node: Node<'tree>) -> Node<'tree> {
        while let Some(inner) = self
            .rules
            .exports
            .iter()
            .find(|(wrapper, _)| *wrapper == node.kind())
            .and_then(|(_, field)| node.child_by_field_name(field))
        {
            node = inner;
        }
        node
    }

    /// A module, namespace or other block: a container that is not itself an item.
    fn module<'tree>(&self, node: Node<'tree>) -> Option<(String, Node<'tree>)> {
        let module = self
            .rules
            .modules
            .iter()
            .find_map(|(kind, module)| (*kind == node.kind()).then_some(*module))?;

        match module {
            Module::Itself(name) => Some((name.to_owned(), node)),
            Module::Block(name) => Some((name.to_owned(), node.child_by_field_name("body")?)),
            Module::Named => {
                let name = self.text(node.child_by_field_name("name")?).to_owned();
                Some((name, node.child_by_field_name("body")?))
            }
        }
    }

    fn found<'tree>(&self, node: Node<'tree>, parent: Option<usize>) -> Vec<Found<'tree>> {
        let Some(shape) = shape(self.rules, node.kind()) else {
            return Vec::new();
        };
        let (kind, container) = match shape {
            Shape::Declarations => {
                return children(node)
                    .into_iter()
                    .filter_map(|declarator| self.bound(declarator, Kind::Function))
                    .map(|found| Found {
                        declarator: true,
                        ..found
                    })
                    .collect();
            }
            Shape::BoundMethod => return self.bound(node, Kind::Method).into_iter().collect(),
            Shape::Implementation => return self.implementation(node).into_iter().collect(),
            Shape::Function => {
                let in_type = parent
                    .and_then(|index| self.out.get(index))
                    .is_some_and(|parsed| matches!(parsed.item.kind, Kind::Impl | Kind::Trait));
                let kind = if in_type {
                    Kind::Method
                } else {
                    Kind::Function
                };
                (kind, false)
            }
            Shape::Item(kind) => (kind, false),
            Shape::Container(kind) => (kind, true),
        };
        let Some(name_node) = node.child_by_field_name("name") else {
            return Vec::new();
        };
        let accessor = children(node)
            .into_iter()
            .find(|child| self.rules.accessors.contains(&child.kind()));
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
            declarator: false,
            body,
            members: body.filter(|_| container),
        }]
    }

    /// `const name = () => {}` and the class field form.
    fn bound<'tree>(&self, node: Node<'tree>, kind: Kind) -> Option<Found<'tree>> {
        let value = node.child_by_field_name("value")?;
        if !self.rules.closures.contains(&value.kind()) {
            return None;
        }
        let name_node = node.child_by_field_name("name")?;
        Some(Found {
            whole: node,
            kind,
            name: self.text(name_node).to_owned(),
            name_nodes: vec![name_node],
            declarator: false,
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
            declarator: false,
            body,
            members: body,
        })
    }
}

const fn line(row: usize) -> usize {
    row.saturating_add(1)
}

fn join(container: &str, name: &str) -> String {
    if container.is_empty() {
        name.to_owned()
    } else {
        format!("{container}::{name}")
    }
}

struct Tokens<'source> {
    rules: &'static ItemRules,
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
            if self.rules.comments.contains(&node.kind()) || self.skip.contains(&node.byte_range())
            {
                continue;
            }
            if node.child_count() > 0 && !self.rules.literals.contains(&node.kind()) {
                let parts = children(node)
                    .into_iter()
                    .filter(|child| !is_separator(self.rules, node, *child));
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
fn is_separator(rules: &ItemRules, parent: Node<'_>, child: Node<'_>) -> bool {
    match child.kind() {
        ";" => rules.member_bodies.contains(&parent.kind()),
        "," => {
            let declarators = shape(rules, parent.kind()) == Some(Shape::Declarations);
            declarators || is_trailing(rules, child) && !is_single_tuple(rules, parent)
        }
        _ => false,
    }
}

fn is_trailing(rules: &ItemRules, comma: Node<'_>) -> bool {
    let mut next = comma.next_sibling();
    while next.is_some_and(|node| rules.comments.contains(&node.kind())) {
        next = next.and_then(|node| node.next_sibling());
    }
    next.is_some_and(|node| matches!(node.kind(), ")" | "]" | "}" | ">"))
}

/// `(a,)` is not `(a)`.
fn is_single_tuple(rules: &ItemRules, node: Node<'_>) -> bool {
    rules.tuples.contains(&node.kind()) && node.named_child_count() == 1
}
