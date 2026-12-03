use std::{cmp::Reverse, collections::BinaryHeap, ops::Range};

use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    arena::{CstArena, NodeId},
    matcher::{
        Matching, equivalent, insert_unique, semantic_equivalent, symbol, unique, wrapper_body,
    },
};

use super::{ConflictReason, Engine, Nodes, indentation, select, trivia, validation::decode_key};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    Program,
    Block,
    ClassBody,
    Object,
    NamedImports,
    Interface,
}

impl Layout {
    pub(super) fn for_kind(kind: &str) -> Option<Self> {
        match kind {
            "program" => Some(Self::Program),
            "statement_block" => Some(Self::Block),
            "class_body" => Some(Self::ClassBody),
            "object" => Some(Self::Object),
            "named_imports" => Some(Self::NamedImports),
            "interface_body" => Some(Self::Interface),
            _ => None,
        }
    }

    pub(super) fn supports(self, sources: &[&CstArena<'_>; 3], ids: [NodeId; 3]) -> bool {
        self != Self::ClassBody
            || sources.iter().zip(ids).all(|(arena, id)| {
                arena
                    .node(id)
                    .children
                    .iter()
                    .all(|&child| arena.node(child).kind != "decorator")
            })
    }

    fn is_set(self) -> bool {
        matches!(self, Self::Object | Self::NamedImports | Self::Interface)
    }

    fn commutes(self, list: &List<'_, '_>, id: NodeId) -> bool {
        let Some((_, name)) = key(list, id) else {
            return false;
        };
        let arena = list.arena;
        let node = arena.node(id);
        match self {
            Self::Program => {
                node.kind == "import_statement"
                    && node
                        .children
                        .iter()
                        .any(|&child| arena.node(child).kind == "import_clause")
            }
            Self::NamedImports => node.kind == "import_specifier",
            Self::Interface => node.kind == "property_signature" && plain_key(name),
            Self::Object => {
                node.kind == "pair"
                    && plain_key(name)
                    && name != b"__proto__"
                    && arena.field(id, "value").is_some_and(|value| {
                        matches!(
                            arena.node(value).kind,
                            "number" | "string" | "true" | "false" | "null"
                        )
                    })
            }
            Self::Block | Self::ClassBody => false,
        }
    }
}

fn plain_key(name: &[u8]) -> bool {
    let Some((&first, rest)) = name.split_first() else {
        return false;
    };
    (first.is_ascii_alphabetic() || matches!(first, b'_' | b'$'))
        && rest
            .iter()
            .all(|&byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$'))
}

struct List<'a, 'src> {
    arena: &'a CstArena<'src>,
    span: Range<usize>,
    items: Vec<NodeId>,
    ranks: FxHashMap<NodeId, usize>,
}

impl<'a, 'src> List<'a, 'src> {
    fn new(arena: &'a CstArena<'src>, id: NodeId, span: Range<usize>) -> Self {
        let items: Vec<_> = arena
            .node(id)
            .children
            .iter()
            .copied()
            .filter(|&child| arena.node(child).is_named)
            .collect();
        Self::with_items(arena, span, items)
    }

    fn with_items(arena: &'a CstArena<'src>, span: Range<usize>, items: Vec<NodeId>) -> Self {
        let ranks = items
            .iter()
            .enumerate()
            .map(|(rank, &id)| (id, rank))
            .collect();
        Self {
            arena,
            span,
            items,
            ranks,
        }
    }

    fn gap(&self, a: NodeId, b: NodeId) -> Option<&'src [u8]> {
        if self.ranks.get(&a)? + 1 != *self.ranks.get(&b)? {
            return None;
        }
        Some(&self.arena.source[self.arena.node(a).end_byte..self.arena.node(b).start_byte])
    }

    fn prefix(&self) -> &'src [u8] {
        let end = self
            .items
            .first()
            .map_or(self.span.end, |&id| self.arena.node(id).start_byte);
        &self.arena.source[self.span.start..end]
    }

    fn suffix(&self) -> &'src [u8] {
        let start = self
            .items
            .last()
            .map_or(self.span.start, |&id| self.arena.node(id).end_byte);
        &self.arena.source[start..self.span.end]
    }
}

type Key<'a> = (&'static str, &'a [u8]);
type Label = usize;

fn key<'src>(list: &List<'_, 'src>, id: NodeId) -> Option<Key<'src>> {
    let kind = list.arena.node(id).kind;
    let family = match kind {
        "pair"
        | "shorthand_property_identifier"
        | "method_definition"
        | "property_signature"
        | "method_signature" => "member",
        _ => kind,
    };
    let name = symbol(list.arena, id)?;
    let normalized = if name.len() >= 2
        && matches!(name[0], b'\'' | b'"')
        && name[0] == name[name.len() - 1]
        && !name.contains(&b'\\')
    {
        &name[1..name.len() - 1]
    } else {
        name
    };
    Some((family, normalized))
}

fn object_key(list: &List<'_, '_>, id: NodeId) -> Option<Vec<u16>> {
    let arena = list.arena;
    let key = match arena.node(id).kind {
        "pair" => arena.field(id, "key")?,
        "shorthand_property_identifier" => id,
        _ => return None,
    };
    let key = if arena.node(key).kind == "computed_property_name" {
        arena
            .node(key)
            .children
            .iter()
            .copied()
            .find(|&id| arena.node(id).is_named && arena.node(id).kind != "comment")?
    } else {
        key
    };
    let kind = arena.node(key).kind;
    if !matches!(
        kind,
        "property_identifier" | "shorthand_property_identifier" | "string"
    ) {
        return None;
    }
    let node = arena.node(key);
    decode_key(std::str::from_utf8(&arena.source[node.start_byte..node.end_byte]).ok()?)
}

struct Table {
    entries: Vec<Nodes>,
    order: [Vec<Label>; 3],
}

fn introduces_duplicate_object_key(
    lists: &[List<'_, '_>; 3],
    table: &Table,
    plan: &[Label],
) -> bool {
    let mut keys = FxHashMap::<_, [usize; 4]>::default();
    for &label in plan {
        let members = table.entries[label];
        let spellings: [_; 3] =
            std::array::from_fn(|side| members[side].and_then(|id| object_key(&lists[side], id)));
        if let Some(Some(key)) = select(spellings.each_ref().map(Option::as_deref)) {
            keys.entry(key.to_vec()).or_default()[3] += 1;
        }
        for (side, spelling) in spellings.into_iter().enumerate() {
            if let Some(spelling) = spelling {
                keys.entry(spelling).or_default()[side] += 1;
            }
        }
    }
    keys.values()
        .any(|counts| counts[3] > 1 && counts[..3].iter().all(|&count| count < counts[3]))
}

impl Table {
    fn from_lists(lists: &[List<'_, '_>; 3], matches: &[Matching; 2]) -> Self {
        let mut table = Self {
            entries: lists[0]
                .items
                .iter()
                .map(|&id| [Some(id), None, None])
                .collect(),
            order: [(0..lists[0].items.len()).collect(), Vec::new(), Vec::new()],
        };
        let local = [
            associate(&lists[0], &lists[1], &matches[0]),
            associate(&lists[0], &lists[2], &matches[1]),
        ];
        let mut left_additions = Vec::new();
        for (i, &id) in lists[1].items.iter().enumerate() {
            let label = local[0][i].unwrap_or_else(|| {
                let label = table.entries.len();
                table.entries.push([None; 3]);
                left_additions.push(id);
                label
            });
            table.entries[label][1] = Some(id);
            table.order[1].push(label);
        }
        let right_additions: Vec<_> = lists[2]
            .items
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(i, id)| local[1][i].is_none().then_some(id))
            .collect();
        let left_keys = by_key(&lists[1], &left_additions);
        let right_keys = by_key(&lists[2], &right_additions);
        let left_hashes = by_hash(&lists[1], &left_additions);
        let right_hashes = by_hash(&lists[2], &right_additions);
        for (i, &id) in lists[2].items.iter().enumerate() {
            let label = local[1][i]
                .or_else(|| {
                    let same_key = key(&lists[2], id).and_then(|k| {
                        unique(&right_keys, &k)?;
                        unique(&left_keys, &k)
                    });
                    let same_hash = || {
                        let hash = fingerprint(&lists[2], id);
                        unique(&right_hashes, &hash)?;
                        unique(&left_hashes, &hash)
                            .filter(|&l| equivalent(lists[1].arena, l, lists[2].arena, id))
                    };
                    let left = same_key.or_else(same_hash)?;
                    let label = table.order[1][lists[1].ranks[&left]];
                    table.entries[label][2].is_none().then_some(label)
                })
                .unwrap_or_else(|| {
                    let label = table.entries.len();
                    table.entries.push([None; 3]);
                    label
                });
            table.entries[label][2] = Some(id);
            table.order[2].push(label);
        }
        table
    }

    fn plan(
        &self,
        lists: &[List<'_, '_>; 3],
        layout: Layout,
    ) -> Result<Vec<Label>, ConflictReason> {
        let live: Vec<_> = self
            .entries
            .iter()
            .map(|ids| is_live(lists, *ids))
            .collect();
        let core: Vec<_> = self
            .entries
            .iter()
            .map(|ids| ids.iter().all(Option::is_some))
            .collect();
        let common = self.order.each_ref().map(|order| {
            order
                .iter()
                .copied()
                .filter(|&label| core[label])
                .collect::<Vec<_>>()
        });
        let [base, left, right] = common.each_ref();
        let spine = if let Some(order) = super::select([base, left, right]) {
            order
        } else if self.commutative_order(layout, lists, &common) {
            base
        } else {
            return Err(ConflictReason::IncompatibleOrder);
        };
        let spine_rank: FxHashMap<_, _> = spine
            .iter()
            .enumerate()
            .map(|(rank, &label)| (label, rank))
            .collect();
        let mut slots = [
            vec![Vec::new(); spine.len() + 1],
            vec![Vec::new(); spine.len() + 1],
        ];
        let mut locations = vec![None; self.entries.len()];
        for side in 1..3 {
            let following = self.following_anchors(side, &spine_rank, spine.len());
            let mut gap = 0;
            for (&label, next) in self.order[side].iter().zip(following) {
                if let Some(rank) = spine_rank.get(&label) {
                    gap = rank + 1;
                } else if live[label] {
                    if gap > next {
                        return Err(ConflictReason::IncompatibleOrder);
                    }
                    if let Some(previous) = locations[label]
                        && previous != gap
                    {
                        let earlier = gap.min(previous);
                        let later = gap.max(previous);
                        if layout == Layout::Program
                            || self.commutative_key(layout, lists, label).is_none()
                            || !spine[earlier..later]
                                .iter()
                                .all(|&item| self.commutative_key(layout, lists, item).is_some())
                        {
                            return Err(ConflictReason::IncompatibleOrder);
                        }
                        locations[label] = Some(earlier);
                    } else {
                        locations[label] = Some(gap);
                    }
                    slots[side - 1][gap].push(label);
                }
            }
        }
        let mut merged = Vec::with_capacity(self.entries.len());
        let [left_slots, right_slots] = slots;
        for (gap, (mut left, mut right)) in left_slots.into_iter().zip(right_slots).enumerate() {
            left.retain(|&label| locations[label] == Some(gap));
            right.retain(|&label| locations[label] == Some(gap));
            if subsequence(&left, &right) {
                merged.extend(right);
            } else if subsequence(&right, &left) {
                merged.extend(left);
            } else {
                let key = |label: Label| {
                    self.entries[label][0]
                        .is_none()
                        .then(|| self.commutative_key(layout, lists, label))
                        .flatten()
                };
                merge_additions(&left, &right, key, &mut merged)?;
            }
            merged.extend(spine.get(gap).copied());
        }
        Ok(merged)
    }

    fn following_anchors(
        &self,
        side: usize,
        ranks: &FxHashMap<Label, usize>,
        end: usize,
    ) -> Vec<usize> {
        let mut following = vec![end; self.order[side].len()];
        let mut next = end;
        for (&label, rank) in self.order[side].iter().zip(&mut following).rev() {
            *rank = next;
            if let Some(&rank) = ranks.get(&label) {
                next = rank;
            }
        }
        following
    }

    fn commutative_order(
        &self,
        layout: Layout,
        lists: &[List<'_, '_>; 3],
        common: &[Vec<Label>; 3],
    ) -> bool {
        // Opaque members and statements are barriers. Only reorder runs of
        // known members or imports whose positions relative to barriers agree.
        if layout == Layout::Program {
            return false;
        }
        let normalized = common.each_ref().map(|order| {
            let mut order = order.clone();
            for run in
                order.split_mut(|label| self.commutative_key(layout, lists, *label).is_none())
            {
                run.sort_unstable();
            }
            order
        });
        normalized[0] == normalized[1] && normalized[0] == normalized[2]
    }

    fn commutative_key<'src>(
        &self,
        layout: Layout,
        lists: &[List<'_, 'src>; 3],
        label: Label,
    ) -> Option<Key<'src>> {
        let mut keys = self.entries[label]
            .iter()
            .zip(lists)
            .filter_map(|(&id, list)| {
                id.map(|id| layout.commutes(list, id).then(|| key(list, id)).flatten())
            });
        let first = keys.next()??;
        keys.all(|key| key == Some(first)).then_some(first)
    }
}

fn merge_additions<'src>(
    left: &[Label],
    right: &[Label],
    key: impl Fn(Label) -> Option<Key<'src>>,
    output: &mut Vec<Label>,
) -> Result<(), ConflictReason> {
    let mut incoming = FxHashMap::<Label, usize>::default();
    let mut outgoing = FxHashMap::<Label, Vec<Label>>::default();
    for side in [left, right] {
        for (index, &label) in side.iter().enumerate() {
            if key(label).is_none() {
                return Err(ConflictReason::ConcurrentAddition);
            }
            let count = incoming.entry(label).or_default();
            if index != 0 {
                *count += 1;
                outgoing.entry(side[index - 1]).or_default().push(label);
            }
        }
    }
    // Respect precedence witnessed on either branch. Only break ties by key
    // where neither branch specifies the relative order.
    let mut ready: BinaryHeap<_> = incoming
        .iter()
        .filter(|&(_, &count)| count == 0)
        .map(|(&label, _)| Reverse((key(label), label)))
        .collect();
    let start = output.len();
    while let Some(Reverse((_, label))) = ready.pop() {
        output.push(label);
        if let Some(children) = outgoing.get(&label) {
            for &child in children {
                if let Some(count) = incoming.get_mut(&child) {
                    *count -= 1;
                    if *count == 0 {
                        ready.push(Reverse((key(child), child)));
                    }
                }
            }
        }
    }
    if output.len() - start != incoming.len() {
        return Err(ConflictReason::IncompatibleOrder);
    }
    Ok(())
}

fn is_live(lists: &[List<'_, '_>; 3], [base, left, right]: Nodes) -> bool {
    match (base, left, right) {
        (Some(_), None, None) => false,
        (Some(b), Some(l), None) => lists[0].arena.text(b) != lists[1].arena.text(l),
        (Some(b), None, Some(r)) => lists[0].arena.text(b) != lists[2].arena.text(r),
        _ => true,
    }
}

fn subsequence(a: &[Label], b: &[Label]) -> bool {
    let mut a = a.iter();
    let mut next = a.next();
    for value in b {
        if next == Some(value) {
            next = a.next();
        }
    }
    next.is_none()
}

fn by_key<'src>(list: &List<'_, 'src>, ids: &[NodeId]) -> FxHashMap<Key<'src>, Option<NodeId>> {
    let mut map = FxHashMap::default();
    for &id in ids {
        if let Some(key) = key(list, id) {
            insert_unique(&mut map, key, id);
        }
    }
    map
}

fn fingerprint(list: &List<'_, '_>, id: NodeId) -> (u16, u64) {
    let node = list.arena.node(id);
    (node.kind_id, node.merkle_hash)
}

fn by_hash(list: &List<'_, '_>, ids: &[NodeId]) -> FxHashMap<(u16, u64), Option<NodeId>> {
    let mut map = FxHashMap::default();
    for &id in ids {
        insert_unique(&mut map, fingerprint(list, id), id);
    }
    map
}

fn associate(base: &List<'_, '_>, side: &List<'_, '_>, matching: &Matching) -> Vec<Option<Label>> {
    let mut assigned = FxHashSet::default();
    let a_keys = by_key(base, &base.items);
    let b_keys = by_key(side, &side.items);
    let a_hashes = by_hash(base, &base.items);
    let b_hashes = by_hash(side, &side.items);
    let mut result = vec![None; side.items.len()];
    for (index, &b) in side.items.iter().enumerate() {
        let a = key(side, b).and_then(|k| {
            unique(&b_keys, &k)?;
            unique(&a_keys, &k)
        });
        if let Some(a) = a {
            assigned.insert(a);
            result[index] = Some(base.ranks[&a]);
        }
    }
    for (index, &b) in side.items.iter().enumerate() {
        if result[index].is_some() {
            continue;
        }
        let matched = matching.base(b).filter(|&a| {
            base.ranks.contains_key(&a) && !assigned.contains(&a) && key(base, a) == key(side, b)
        });
        let a = matched.or_else(|| {
            let fingerprint = fingerprint(side, b);
            unique(&b_hashes, &fingerprint)?;
            unique(&a_hashes, &fingerprint)
                .filter(|&a| !assigned.contains(&a) && equivalent(base.arena, a, side.arena, b))
        });
        if let Some(a) = a {
            assigned.insert(a);
            result[index] = Some(base.ranks[&a]);
        }
    }
    align_slots(base, side, &mut result);
    result
}

fn align_slots(base: &List<'_, '_>, side: &List<'_, '_>, map: &mut [Option<Label>]) {
    let anchors: Vec<_> = map
        .iter()
        .enumerate()
        .filter_map(|(i, &label)| label.map(|label| (label, i)))
        .chain(std::iter::once((base.items.len(), side.items.len())))
        .collect();
    if !anchors.windows(2).all(|pair| pair[0].0 < pair[1].0) {
        return;
    }
    let (mut a_start, mut b_start) = (0, 0);
    for (a_end, b_end) in anchors {
        if a_end - a_start == b_end - b_start {
            for (a, b) in (a_start..a_end).zip(b_start..b_end) {
                let base_id = base.items[a];
                let side_id = side.items[b];
                let node = base.arena.node(base_id);
                if node.kind_id == side.arena.node(side_id).kind_id
                    && (equivalent(base.arena, base_id, side.arena, side_id)
                        || matches!(
                            node.kind,
                            "return_statement"
                                | "throw_statement"
                                | "comment"
                                | "expression_statement"
                        ))
                {
                    map[b] = Some(a);
                }
            }
        }
        (a_start, b_start) = (a_end + 1, b_end + 1);
    }
}

struct Wrapper {
    side: usize,
    outer: NodeId,
    inner: Vec<NodeId>,
    labels: Range<Label>,
    body_is_member: bool,
}

impl Wrapper {
    fn detect(
        base: &List<'_, '_>,
        base_parent: NodeId,
        list: &List<'_, '_>,
        side: usize,
        outer: NodeId,
        matching: &Matching,
    ) -> Option<Self> {
        if matching.base(outer).is_some() {
            return None;
        }
        let body = wrapper_body(list.arena, outer)?;
        if let Some(label) = matching
            .base(body)
            .and_then(|old| base.ranks.get(&old).copied())
        {
            return Some(Self {
                side,
                outer,
                inner: vec![body],
                labels: label..label + 1,
                body_is_member: true,
            });
        }
        let inner: Vec<_> = list
            .arena
            .node(body)
            .children
            .iter()
            .copied()
            .filter(|&id| list.arena.node(id).is_named)
            .collect();
        if inner.is_empty() {
            return None;
        }
        let start = inner
            .iter()
            .enumerate()
            .find_map(|(i, &id)| {
                let label = *base.ranks.get(&matching.base(id)?)?;
                label.checked_sub(i)
            })
            .or_else(|| {
                (inner.len() == base.items.len() && matching.other(base_parent) == Some(body))
                    .then_some(0)
            })?;
        let labels = start..start + inner.len();
        if !base
            .items
            .get(labels.clone())?
            .iter()
            .zip(&inner)
            .all(|(&old, &inside)| {
                matching.other(old) == Some(inside)
                    || semantic_equivalent(base.arena, old, list.arena, inside)
            })
        {
            return None;
        }
        Some(Self {
            side,
            outer,
            inner,
            labels,
            body_is_member: false,
        })
    }

    fn outer_boundary(&self, mut nodes: Nodes) -> Nodes {
        nodes[self.side] = Some(self.outer);
        nodes
    }
}

fn find_wrappers(
    lists: &[List<'_, '_>; 3],
    base_parent: NodeId,
    matches: &[Matching; 2],
) -> Vec<Wrapper> {
    (1..3)
        .flat_map(|side| {
            lists[side].items.iter().filter_map(move |&outer| {
                Wrapper::detect(
                    &lists[0],
                    base_parent,
                    &lists[side],
                    side,
                    outer,
                    &matches[side - 1],
                )
            })
        })
        .collect()
}

fn project_wrappers<'a, 'src>(
    lists: &[List<'a, 'src>; 3],
    wrappers: &[Wrapper],
) -> [List<'a, 'src>; 3] {
    let by_outer: FxHashMap<_, _> = wrappers.iter().map(|w| ((w.side, w.outer), w)).collect();
    std::array::from_fn(|side| {
        let list = &lists[side];
        let items = list
            .items
            .iter()
            .flat_map(|id| {
                by_outer
                    .get(&(side, *id))
                    .map_or(std::slice::from_ref(id), |w| w.inner.as_slice())
            })
            .copied()
            .collect();
        List::with_items(list.arena, list.span.clone(), items)
    })
}

fn locate_wrappers<'a>(
    wrappers: &'a [Wrapper],
    table: &Table,
    plan: &[Label],
) -> Result<FxHashMap<usize, &'a Wrapper>, ConflictReason> {
    if wrappers.is_empty() {
        return Ok(FxHashMap::default());
    }
    let indices: FxHashMap<_, _> = plan
        .iter()
        .enumerate()
        .map(|(i, &label)| (label, i))
        .collect();
    let mut occupied = FxHashSet::default();
    let mut groups = FxHashMap::default();
    for wrapper in wrappers {
        let start = *indices
            .get(&wrapper.labels.start)
            .ok_or(ConflictReason::IncompatibleOrder)?;
        let group = plan
            .get(start..start + wrapper.inner.len())
            .ok_or(ConflictReason::IncompatibleOrder)?;
        if !group.iter().copied().eq(wrapper.labels.clone())
            || !group.iter().zip(&wrapper.inner).all(|(&label, &inside)| {
                let nodes = table.entries[label];
                nodes[wrapper.side] == Some(inside)
                    && nodes[3 - wrapper.side].is_some()
                    && occupied.insert(label)
            })
        {
            return Err(ConflictReason::IncompatibleOrder);
        }
        groups.insert(start, wrapper);
    }
    Ok(groups)
}

impl<'src> Engine<'_, 'src> {
    pub(super) fn sequence(
        &mut self,
        ids: [NodeId; 3],
        layout: Layout,
        name: Option<&'src [u8]>,
        depth: usize,
    ) -> Result<(), ConflictReason> {
        let lists =
            std::array::from_fn(|i| List::new(&self.sources[i], ids[i], self.span(i, ids[i])));
        let matches = self.matches.as_ref().ok_or(ConflictReason::InvalidInput)?;
        let wrappers = if matches!(layout, Layout::Program | Layout::Block) {
            find_wrappers(&lists, ids[0], matches)
        } else {
            Vec::new()
        };
        let expanded = (!wrappers.is_empty()).then(|| project_wrappers(&lists, &wrappers));
        let projected = expanded.as_ref().unwrap_or(&lists);
        let table = Table::from_lists(projected, matches);
        let plan = table.plan(projected, layout)?;
        if layout == Layout::Object && introduces_duplicate_object_key(projected, &table, &plan) {
            return Err(ConflictReason::DuplicateObjectKey);
        }
        let groups = locate_wrappers(&wrappers, &table, &plan)?;
        let Some(&first) = plan.first() else {
            if let Some(list) = lists.iter().skip(1).find(|list| list.items.is_empty()) {
                self.output.extend_from_slice(list.prefix());
            } else if layout != Layout::Program {
                self.output.extend_from_slice(b"{}");
            }
            return Ok(());
        };
        let first = groups.get(&0).map_or(table.entries[first], |w| {
            w.outer_boundary(table.entries[first])
        });
        let prefix = std::array::from_fn(|i| {
            (first[i].is_some() && first[i] == lists[i].items.first().copied())
                .then(|| lists[i].prefix())
        });
        let fallback = if lists[1].items.is_empty() {
            &lists[2]
        } else {
            &lists[1]
        };
        let prefix = if prefix.iter().any(Option::is_some) {
            trivia(prefix)
        } else {
            fallback.prefix()
        };
        self.output.extend_from_slice(prefix);
        let mut index = 0;
        let mut last: Nodes = [None; 3];
        while let Some(&label) = plan.get(index) {
            let group = groups.get(&index).copied();
            let nodes = table.entries[label];
            let next = group.map_or(nodes, |w| w.outer_boundary(nodes));
            if index > 0 {
                let gaps = std::array::from_fn(|i| lists[i].gap(last[i]?, next[i]?));
                if gaps.iter().any(Option::is_some) {
                    self.output.extend_from_slice(trivia(gaps));
                } else {
                    self.separator(layout, &lists, last, next);
                }
            }
            let start = self.output.len();
            if let Some(wrapper) = group {
                self.render_wrapper(wrapper, &table, name, depth + 1);
                index += wrapper.inner.len();
                last = wrapper.outer_boundary(table.entries[plan[index - 1]]);
            } else {
                self.node(nodes, name, depth + 1);
                index += 1;
                last = nodes;
            }
            if matches!(layout, Layout::Program | Layout::Block | Layout::ClassBody) {
                self.statements.insert((
                    start,
                    self.output.len(),
                    lists[0].arena.node(ids[0]).kind,
                ));
            }
        }
        let suffix = std::array::from_fn(|i| {
            (last[i].is_some() && last[i] == lists[i].items.last().copied())
                .then(|| lists[i].suffix())
        });
        let suffix = if suffix.iter().any(Option::is_some) {
            trivia(suffix)
        } else {
            fallback.suffix()
        };
        self.output.extend_from_slice(suffix);
        Ok(())
    }

    fn render_wrapper(
        &mut self,
        wrapper: &Wrapper,
        table: &Table,
        name: Option<&'src [u8]>,
        depth: usize,
    ) {
        let side = wrapper.side;
        let arena = &self.sources[side];
        let outer = arena.node(wrapper.outer);
        let mut cursor = outer.start_byte;
        let prior_indent = self.indentation;
        for (label, &inside) in wrapper.labels.clone().zip(&wrapper.inner) {
            let node = arena.node(inside);
            self.output
                .extend_from_slice(&arena.source[cursor..node.start_byte]);
            let nodes = table.entries[label];
            let member_indent = |arena: &CstArena<'src>, id| {
                if wrapper.body_is_member {
                    let first = arena
                        .node(id)
                        .children
                        .iter()
                        .copied()
                        .find(|&child| arena.node(child).is_named)?;
                    indentation::at(arena.source, arena.node(first).start_byte)
                } else {
                    indentation::at(arena.source, arena.node(id).start_byte)
                }
            };
            self.indentation = member_indent(arena, inside)
                .map(|target| indentation::Indentation {
                    original: std::array::from_fn(|i| member_indent(&self.sources[i], nodes[i]?)),
                    target,
                })
                .or(prior_indent);
            let start = self.output.len();
            self.node(nodes, name, depth + 1);
            let parent_kind = if wrapper.body_is_member {
                outer.kind
            } else {
                "statement_block"
            };
            self.statements
                .insert((start, self.output.len(), parent_kind));
            cursor = node.end_byte;
        }
        self.indentation = prior_indent;
        self.output
            .extend_from_slice(&arena.source[cursor..outer.end_byte]);
    }

    fn separator(
        &mut self,
        layout: Layout,
        lists: &[List<'_, '_>; 3],
        previous: Nodes,
        next: Nodes,
    ) {
        let is_comment = |ids: Nodes| {
            ids.into_iter()
                .enumerate()
                .find_map(|(i, id)| {
                    let id = id?;
                    Some((
                        lists[i].arena.node(id).kind == "comment",
                        lists[i].arena.text(id).starts_with(b"//"),
                    ))
                })
                .unwrap_or_default()
        };
        let (previous_comment, line_comment) = is_comment(previous);
        if !previous_comment {
            match layout {
                Layout::Object | Layout::NamedImports => self.output.push(b','),
                Layout::Interface => self.output.push(b';'),
                _ => {}
            }
        }
        let indent = next.into_iter().enumerate().find_map(|(i, id)| {
            let node = lists[i].arena.node(id?);
            let prefix = &lists[i].arena.source[..node.start_byte];
            let width = prefix
                .iter()
                .rev()
                .take_while(|&&b| b == b' ' || b == b'\t')
                .count();
            let start = prefix.len() - width;
            (start == 0 || prefix[start - 1] == b'\n').then_some(&prefix[start..])
        });
        if !layout.is_set() || line_comment || indent.is_some() {
            self.output.extend_from_slice(self.newline);
            self.output.extend_from_slice(indent.unwrap_or_default());
        } else {
            self.output.push(b' ');
        }
    }
}
