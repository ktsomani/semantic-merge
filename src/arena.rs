use std::hash::{Hash, Hasher};

use rustc_hash::FxHasher;
use tree_sitter::{Parser, Tree};

use crate::MergeError;

pub type NodeId = u32;
pub const ROOT: NodeId = 0;
const MAX_CST_NODES: usize = 500_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dialect {
    #[default]
    TypeScript,
    Tsx,
}

#[derive(Debug)]
pub struct ArenaNode {
    pub kind_id: u16,
    pub kind: &'static str,
    pub start_byte: usize,
    pub end_byte: usize,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub height: u32,
    pub merkle_hash: u64,
    pub semantic_hash: u64,
    pub(crate) semantic_height: u32,
    pub is_named: bool,
    pub field: Option<&'static str>,
    pub subtree_end: NodeId,
}

#[derive(Debug)]
pub struct CstArena<'a> {
    pub source: &'a [u8],
    pub nodes: Vec<ArenaNode>,
    pub has_errors: bool,
}

impl<'a> CstArena<'a> {
    pub fn parse(source: &'a [u8], dialect: Dialect) -> Result<Self, MergeError> {
        Self::from_tree(source, &parse_tree(source, dialect)?)
    }

    pub fn from_tree(source: &'a [u8], tree: &Tree) -> Result<Self, MergeError> {
        let root = tree.root_node();
        if root.end_byte() > source.len() {
            return Err(MergeError::SourceRange);
        }
        let count = root.descendant_count();
        if count > MAX_CST_NODES {
            return Err(MergeError::TreeTooLarge {
                actual: count,
                limit: MAX_CST_NODES,
            });
        }
        let mut cursor = tree.walk();
        let mut nodes: Vec<ArenaNode> = Vec::with_capacity(count);
        let mut parent = None;
        loop {
            let current = cursor.node();
            let id = NodeId::try_from(nodes.len()).map_err(|_| MergeError::ArenaOverflow)?;
            nodes.push(ArenaNode {
                kind_id: current.kind_id(),
                kind: current.kind(),
                start_byte: current.start_byte(),
                end_byte: current.end_byte(),
                parent,
                children: Vec::with_capacity(current.child_count()),
                height: 0,
                merkle_hash: 0,
                semantic_hash: 0,
                semantic_height: 0,
                is_named: current.is_named(),
                field: cursor.field_name(),
                subtree_end: id,
            });
            if let Some(parent_id) = parent {
                nodes[parent_id as usize].children.push(id);
            }
            if cursor.goto_first_child() {
                parent = Some(id);
                continue;
            }
            let mut finished = id;
            loop {
                let subtree_end =
                    NodeId::try_from(nodes.len()).map_err(|_| MergeError::ArenaOverflow)?;
                let node = &nodes[finished as usize];
                let mut hash = FxHasher::default();
                node.kind_id.hash(&mut hash);
                let mut height = 0;
                if node.children.is_empty() {
                    source[node.start_byte..node.end_byte].hash(&mut hash);
                } else {
                    for &child in &node.children {
                        let child = &nodes[child as usize];
                        child.merkle_hash.hash(&mut hash);
                        height = height.max(child.height + 1);
                    }
                }
                let (semantic_hash, semantic_height) =
                    semantic_fingerprint(&nodes, finished, source);
                let node = &mut nodes[finished as usize];
                node.height = height;
                node.merkle_hash = hash.finish();
                node.semantic_hash = semantic_hash;
                node.semantic_height = semantic_height;
                node.subtree_end = subtree_end;
                if cursor.goto_next_sibling() {
                    break;
                }
                let Some(parent_id) = node.parent else {
                    return Ok(Self {
                        source,
                        nodes,
                        has_errors: tree.root_node().has_error(),
                    });
                };
                cursor.goto_parent();
                finished = parent_id;
                parent = nodes[parent_id as usize].parent;
            }
        }
    }

    pub fn node(&self, id: NodeId) -> &ArenaNode {
        &self.nodes[id as usize]
    }

    pub fn text(&self, id: NodeId) -> &'a [u8] {
        let node = self.node(id);
        &self.source[node.start_byte..node.end_byte]
    }

    pub fn field(&self, id: NodeId, field: &str) -> Option<NodeId> {
        self.node(id)
            .children
            .iter()
            .copied()
            .find(|&child| self.node(child).field == Some(field))
    }
}

fn semantic_fingerprint(nodes: &[ArenaNode], id: NodeId, source: &[u8]) -> (u64, u32) {
    let node = &nodes[id as usize];
    let mut hash = FxHasher::default();
    node.kind_id.hash(&mut hash);
    let mut height = 0;
    let raw = &source[node.start_byte..node.end_byte];
    if node.kind == "string" {
        for byte in string_content(nodes, node, raw) {
            byte.hash(&mut hash);
        }
    } else if node.children.is_empty() {
        if node.kind != "program" {
            raw.hash(&mut hash);
        }
    } else {
        for id in semantic_children(nodes, id) {
            let child = &nodes[id as usize];
            child.field.hash(&mut hash);
            child.semantic_hash.hash(&mut hash);
            height = height.max(child.semantic_height + 1);
        }
    }
    (hash.finish(), height)
}

pub(crate) fn semantic_children(nodes: &[ArenaNode], id: NodeId) -> impl Iterator<Item = NodeId> {
    let parent = &nodes[id as usize];
    parent
        .children
        .iter()
        .copied()
        .enumerate()
        .filter_map(move |(index, id)| {
            let child = &nodes[id as usize];
            (!stylistic_token(nodes, parent, index, child)).then_some(id)
        })
}

fn stylistic_token(
    nodes: &[ArenaNode],
    parent: &ArenaNode,
    index: usize,
    child: &ArenaNode,
) -> bool {
    if child.is_named {
        return false;
    }
    match child.kind {
        ";" => {
            matches!(
                parent.kind,
                "expression_statement"
                    | "return_statement"
                    | "throw_statement"
                    | "break_statement"
                    | "continue_statement"
                    | "debugger_statement"
                    | "lexical_declaration"
                    | "variable_declaration"
                    | "import_statement"
                    | "export_statement"
                    | "type_alias_declaration"
            ) && parent.children[index + 1..]
                .iter()
                .all(|&id| nodes[id as usize].kind == "comment")
        }
        "," => {
            matches!(
                parent.kind,
                "arguments"
                    | "formal_parameters"
                    | "array"
                    | "array_pattern"
                    | "object"
                    | "object_pattern"
                    | "named_imports"
                    | "export_clause"
                    | "type_arguments"
                    | "type_parameters"
                    | "tuple_type"
            ) && parent.children[..index]
                .iter()
                .rev()
                .map(|&id| &nodes[id as usize])
                .find(|node| node.kind != "comment")
                .is_some_and(|node| node.is_named)
                && parent.children[index + 1..]
                    .iter()
                    .map(|&id| nodes[id as usize].kind)
                    .find(|&kind| kind != "comment")
                    .is_some_and(|kind| matches!(kind, ")" | "]" | "}" | ">"))
        }
        _ => false,
    }
}

// Preserve escapes other than the two quote escapes, and keep literal string
// whitespace. A fragment on its own has no enclosing quotes to remove.
pub(crate) fn string_content<'src>(
    nodes: &[ArenaNode],
    node: &ArenaNode,
    text: &'src [u8],
) -> impl Iterator<Item = u8> + use<'src> {
    // JSX attribute backslashes are literal.
    let escapes = !node
        .parent
        .is_some_and(|id| nodes[id as usize].kind == "jsx_attribute");
    let inner = match text {
        [quote @ (b'\'' | b'"'), inner @ .., end] if quote == end => inner,
        _ => text,
    };
    let mut bytes = inner.iter().copied();
    let mut pending = None;
    std::iter::from_fn(move || {
        // A pending byte is the second half of an escape. Consume it literally.
        if let Some(byte) = pending.take() {
            return Some(byte);
        }
        let byte = bytes.next()?;
        if !escapes || byte != b'\\' {
            return Some(byte);
        }
        match bytes.next() {
            Some(quote @ (b'\'' | b'"')) => Some(quote),
            next => {
                pending = next;
                Some(byte)
            }
        }
    })
}

pub(crate) fn parse_tree(source: &[u8], dialect: Dialect) -> Result<Tree, MergeError> {
    let mut parser = Parser::new();
    let language = match dialect {
        Dialect::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        Dialect::Tsx => tree_sitter_typescript::LANGUAGE_TSX,
    };
    parser.set_language(&language.into())?;
    parser.parse(source, None).ok_or(MergeError::ParseCancelled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preorder_ranges_hashes_and_trivia() -> Result<(), MergeError> {
        let a = CstArena::parse(b"const  x = {a: 1}; // keep\n", Dialect::TypeScript)?;
        let b = CstArena::parse(b"const x={a:1}; // keep\n", Dialect::TypeScript)?;
        let c = CstArena::parse(b"const x={a:2}; // keep\n", Dialect::TypeScript)?;
        assert_eq!(a.node(ROOT).merkle_hash, b.node(ROOT).merkle_hash);
        assert_ne!(a.node(ROOT).merkle_hash, c.node(ROOT).merkle_hash);
        assert_eq!(a.node(ROOT).subtree_end as usize, a.nodes.len());
        assert_eq!(a.text(a.node(ROOT).children[1]), b"// keep");
        for (id, node) in a.nodes.iter().enumerate() {
            let height = node
                .children
                .iter()
                .map(|&child| a.node(child).height + 1)
                .max();
            assert_eq!(node.height, height.unwrap_or_default());
            for &child in &node.children {
                assert_eq!(a.node(child).parent, Some(id as NodeId));
                assert!(child > id as NodeId && child < node.subtree_end);
            }
        }
        Ok(())
    }

    #[test]
    fn parses_tsx_with_jsx_nodes() -> Result<(), MergeError> {
        let arena = CstArena::parse(b"const view = <div />;", Dialect::Tsx)?;
        assert!(!arena.has_errors);
        assert!(
            arena
                .nodes
                .iter()
                .any(|node| node.kind == "jsx_self_closing_element")
        );
        Ok(())
    }

    #[test]
    fn semantic_hash_distinguishes_array_holes_and_keeps_literal_contents() -> Result<(), MergeError>
    {
        let hash = |text: &[u8]| {
            CstArena::parse(text, Dialect::TypeScript).map(|arena| arena.node(ROOT).semantic_hash)
        };
        assert_eq!(
            hash(b"const x = ['I\\'m',];")?,
            hash(b"const x = [\"I'm\"]")?
        );
        assert_ne!(hash(b"const x = [1,];")?, hash(b"const x = [1,,];")?);
        assert_ne!(hash(b"const x = ' a ';")?, hash(b"const x = 'a';")?);
        let jsx = |text: &[u8]| {
            CstArena::parse(text, Dialect::Tsx).map(|arena| arena.node(ROOT).semantic_hash)
        };
        assert_eq!(
            jsx(b"const el = <div id='left' />;")?,
            jsx(b"const el = <div id=\"left\" />;")?
        );
        Ok(())
    }
}
