use rustc_hash::FxHashMap;

use crate::arena::{ArenaNode, CstArena, NodeId, ROOT, semantic_children, string_content};

#[derive(Debug)]
pub struct Matching {
    forward: Vec<Option<NodeId>>,
    reverse: Vec<Option<NodeId>>,
}

impl Matching {
    pub fn other(&self, base: NodeId) -> Option<NodeId> {
        self.forward[base as usize]
    }

    pub fn base(&self, other: NodeId) -> Option<NodeId> {
        self.reverse[other as usize]
    }

    fn pair(&mut self, base: NodeId, other: NodeId) {
        self.forward[base as usize] = Some(other);
        self.reverse[other as usize] = Some(base);
    }
}

pub fn match_trees(base: &CstArena<'_>, other: &CstArena<'_>) -> Matching {
    let mut matching = Matching {
        forward: vec![None; base.nodes.len()],
        reverse: vec![None; other.nodes.len()],
    };
    if base.node(ROOT).kind_id != other.node(ROOT).kind_id {
        return matching;
    }
    matching.pair(ROOT, ROOT);
    if equivalent(base, ROOT, other, ROOT) {
        pair_subtree(&mut matching, base, ROOT, ROOT);
        return matching;
    }
    match_exact(base, other, &mut matching, Fingerprints::Merkle);
    match_exact(base, other, &mut matching, Fingerprints::Semantic);
    match_containers(base, other, &mut matching);
    matching
}

type Fingerprint = (u16, u64);
type Context = (NodeId, Fingerprint);

#[derive(Clone, Copy)]
enum Fingerprints {
    Merkle,
    Semantic,
}

impl Fingerprints {
    fn key(self, node: &ArenaNode) -> Fingerprint {
        (
            node.kind_id,
            match self {
                Self::Merkle => node.merkle_hash,
                Self::Semantic => node.semantic_hash,
            },
        )
    }

    fn height(self, node: &ArenaNode) -> usize {
        (match self {
            Self::Merkle => node.height,
            Self::Semantic => node.semantic_height,
        }) as usize
    }
}

fn match_exact(
    base: &CstArena<'_>,
    other: &CstArena<'_>,
    matching: &mut Matching,
    fingerprints: Fingerprints,
) {
    let a_buckets = by_height(base, fingerprints);
    let b_buckets = by_height(other, fingerprints);
    for (a_ids, b_ids) in a_buckets.iter().zip(&b_buckets).rev() {
        let mut a_global = FxHashMap::default();
        let mut a_local = FxHashMap::<Context, usize>::default();
        let mut b_global = FxHashMap::default();
        let mut b_local = FxHashMap::<Context, Vec<NodeId>>::default();
        for &id in a_ids.iter().filter(|&&id| matching.other(id).is_none()) {
            let node = base.node(id);
            let key = fingerprints.key(node);
            insert_unique(&mut a_global, key, id);
            if let Some(parent) = node
                .parent
                .filter(|&parent| matching.other(parent).is_some())
            {
                *a_local.entry((parent, key)).or_default() += 1;
            }
        }
        for &id in b_ids
            .iter()
            .rev()
            .filter(|&&id| matching.base(id).is_none())
        {
            let node = other.node(id);
            let key = fingerprints.key(node);
            insert_unique(&mut b_global, key, id);
            if let Some(parent) = node
                .parent
                .filter(|&parent| matching.base(parent).is_some())
            {
                b_local.entry((parent, key)).or_default().push(id);
            }
        }
        for &a in a_ids {
            if matching.other(a).is_some() {
                continue;
            }
            let node = base.node(a);
            let key = fingerprints.key(node);
            let contextual = |parent| {
                let other_parent = matching.other(parent)?;
                let count = a_local.get_mut(&(parent, key))?;
                let candidates = b_local.get_mut(&(other_parent, key))?;
                // Within an already matched parent, stable occurrence order
                // disambiguates identical siblings with equal multiplicity.
                if *count != candidates.len() {
                    return None;
                }
                *count -= 1;
                candidates.pop()
            };
            let b = node.parent.and_then(contextual).or_else(|| {
                unique::<Fingerprint>(&a_global, &key)?;
                unique::<Fingerprint>(&b_global, &key)
            });
            if let Some(b) = b.filter(|&id| matching.base(id).is_none()) {
                match fingerprints {
                    Fingerprints::Merkle if equivalent(base, a, other, b) => {
                        pair_subtree(matching, base, a, b);
                    }
                    Fingerprints::Semantic if semantic_equivalent(base, a, other, b) => {
                        walk_semantic(base, a, other, b, |a, b| {
                            if matching.other(a).is_none() && matching.base(b).is_none() {
                                matching.pair(a, b);
                            }
                        });
                    }
                    _ => {}
                }
            }
        }
    }
}

fn by_height(arena: &CstArena<'_>, fingerprints: Fingerprints) -> Vec<Vec<NodeId>> {
    let max = arena
        .nodes
        .iter()
        .map(|node| fingerprints.height(node))
        .max()
        .unwrap_or_default();
    let mut buckets = vec![Vec::new(); max + 1];
    for (id, node) in arena.nodes.iter().enumerate().skip(1) {
        buckets[fingerprints.height(node)].push(id as NodeId);
    }
    buckets
}

pub(crate) fn semantic_equivalent(
    a: &CstArena<'_>,
    x: NodeId,
    b: &CstArena<'_>,
    y: NodeId,
) -> bool {
    a.node(x).semantic_hash == b.node(y).semantic_hash && walk_semantic(a, x, b, y, |_, _| {})
}

fn walk_semantic(
    a: &CstArena<'_>,
    x: NodeId,
    b: &CstArena<'_>,
    y: NodeId,
    mut visit: impl FnMut(NodeId, NodeId),
) -> bool {
    let mut stack = vec![(x, y)];
    while let Some((left, right)) = stack.pop() {
        let l = a.node(left);
        let r = b.node(right);
        if l.kind_id != r.kind_id || (left != x && l.field != r.field) {
            return false;
        }
        visit(left, right);
        if l.kind == "string" {
            if !string_content(&a.nodes, l, a.text(left)).eq(string_content(
                &b.nodes,
                r,
                b.text(right),
            )) {
                return false;
            }
        } else if l.children.is_empty() && r.children.is_empty() {
            if l.kind != "program" && a.text(left) != b.text(right) {
                return false;
            }
        } else {
            let mut lc = semantic_children(&a.nodes, left);
            let mut rc = semantic_children(&b.nodes, right);
            loop {
                match (lc.next(), rc.next()) {
                    (Some(l), Some(r)) => stack.push((l, r)),
                    (None, None) => break,
                    _ => return false,
                }
            }
        }
    }
    true
}

pub(crate) fn insert_unique<K: std::hash::Hash + Eq>(
    map: &mut FxHashMap<K, Option<NodeId>>,
    key: K,
    id: NodeId,
) {
    map.entry(key)
        .and_modify(|value| *value = None)
        .or_insert(Some(id));
}

pub(crate) fn unique<K: std::hash::Hash + Eq>(
    map: &FxHashMap<K, Option<NodeId>>,
    key: &K,
) -> Option<NodeId> {
    map.get(key).copied().flatten()
}

fn pair_subtree(matching: &mut Matching, arena: &CstArena<'_>, a: NodeId, b: NodeId) {
    for offset in 0..arena.node(a).subtree_end - a {
        matching.pair(a + offset, b + offset);
    }
}

pub(crate) fn equivalent(a: &CstArena<'_>, x: NodeId, b: &CstArena<'_>, y: NodeId) -> bool {
    let left = a.node(x);
    let right = b.node(y);
    let size = left.subtree_end - x;
    if left.merkle_hash != right.merkle_hash || size != right.subtree_end - y {
        return false;
    }
    if a.text(x) == b.text(y) && left.kind_id == right.kind_id {
        return true;
    }
    (0..size).all(|offset| {
        let l = a.node(x + offset);
        let r = b.node(y + offset);
        l.kind_id == r.kind_id
            && l.children.len() == r.children.len()
            && (offset == 0 || l.field == r.field)
            && (!l.children.is_empty() || a.text(x + offset) == b.text(y + offset))
    })
}

fn match_containers(base: &CstArena<'_>, other: &CstArena<'_>, matching: &mut Matching) {
    let mut candidates = FxHashMap::<NodeId, u32>::default();
    for a in (1..base.nodes.len() as NodeId).rev() {
        let node = base.node(a);
        if !node.is_named || node.children.is_empty() || matching.other(a).is_some() {
            continue;
        }
        candidates.clear();
        for descendant in a + 1..node.subtree_end {
            let mut ancestor = matching
                .other(descendant)
                .and_then(|b| other.node(b).parent);
            while let Some(b) = ancestor {
                // Keep considering deeper matches after a wrapper is inserted.
                let candidate = other.node(b);
                if candidate.kind_id == node.kind_id && matching.base(b).is_none() {
                    *candidates.entry(b).or_default() += 1;
                }
                ancestor = candidate.parent;
            }
        }
        let name = symbol(base, a);
        let mapped_parent = node.parent.and_then(|parent| matching.other(parent));
        let mut best = None;
        let mut best_score = (0u32, 1u32);
        let mut best_context = false;
        for (&b, &shared) in &candidates {
            let candidate = other.node(b);
            let total = (node.subtree_end - a - 1).saturating_add(candidate.subtree_end - b - 1);
            if u64::from(shared) * 4 < u64::from(total)
                || name.zip(symbol(other, b)).is_some_and(|(x, y)| x != y)
            {
                continue;
            }
            let score = u64::from(shared) * u64::from(best_score.1);
            let previous = u64::from(best_score.0) * u64::from(total);
            let context = mapped_parent.is_some() && mapped_parent == candidate.parent;
            if score > previous
                || (score == previous
                    && (context, std::cmp::Reverse(b))
                        > (best_context, std::cmp::Reverse(best.unwrap_or(NodeId::MAX))))
            {
                best = Some(b);
                best_score = (shared, total);
                best_context = context;
            }
        }
        if let Some(b) = best {
            matching.pair(a, b);
        }
    }
}

pub(crate) fn wrapper_body(arena: &CstArena<'_>, id: NodeId) -> Option<NodeId> {
    let field = match arena.node(id).kind {
        "try_statement" | "for_statement" | "while_statement" => "body",
        "if_statement" => "consequence",
        _ => return None,
    };
    arena
        .field(id, field)
        .filter(|&body| arena.node(body).kind == "statement_block")
}

pub(crate) fn symbol<'a>(arena: &CstArena<'a>, id: NodeId) -> Option<&'a [u8]> {
    let node = arena.node(id);
    match node.kind {
        "import_statement" => arena.field(id, "source").map(|source| arena.text(source)),
        "import_specifier" => arena
            .field(id, "alias")
            .or_else(|| arena.field(id, "name"))
            .map(|name| arena.text(name)),
        "shorthand_property_identifier" => Some(arena.text(id)),
        "export_statement" => arena
            .field(id, "declaration")
            .and_then(|child| symbol(arena, child)),
        "lexical_declaration" | "variable_declaration" => {
            let mut declarations = node
                .children
                .iter()
                .copied()
                .filter(|&child| arena.node(child).kind == "variable_declarator");
            let child = declarations.next()?;
            if declarations.next().is_some() {
                return None;
            }
            symbol(arena, child)
        }
        _ => arena
            .field(id, "name")
            .or_else(|| arena.field(id, "key"))
            .filter(|&name| {
                matches!(
                    arena.node(name).kind,
                    "identifier"
                        | "property_identifier"
                        | "private_property_identifier"
                        | "type_identifier"
                        | "string"
                        | "number"
                )
            })
            .map(|name| arena.text(name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MergeError, arena::Dialect};

    #[test]
    fn locates_a_move_and_an_edited_container() -> Result<(), MergeError> {
        let old = CstArena::parse(
            b"function calc(n: number) { return n + 1; }\nconst x = 9;",
            Dialect::TypeScript,
        )?;
        let moved = CstArena::parse(
            b"const x = 9;\nfunction calc(n: number) { return n + 1; }",
            Dialect::TypeScript,
        )?;
        let edited = CstArena::parse(
            b"function calc(n: number) { return n + 2; }\nconst x = 9;",
            Dialect::TypeScript,
        )?;
        let id = old.node(ROOT).children[0];
        let moved_id = moved.node(ROOT).children[1];
        let exact = match_trees(&old, &moved);
        assert_eq!(exact.other(id), Some(moved_id));
        assert_eq!(exact.base(moved_id), Some(id));
        assert_eq!(
            exact.other(old.field(id, "body").ok_or(MergeError::ParseCancelled)?),
            moved.field(moved_id, "body")
        );
        let fuzzy = match_trees(&old, &edited);
        assert_eq!(fuzzy.other(id), Some(edited.node(ROOT).children[0]));
        Ok(())
    }
}
