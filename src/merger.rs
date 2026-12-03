mod indentation;
mod sequence;
mod validation;

use std::{cell::OnceCell, ops::Range};

use imara_diff::{Algorithm, Diff, InternedInput, sources::byte_lines};
use rustc_hash::FxHashSet;
use serde::Serialize;

use crate::{
    MAX_INPUT_BYTES, MergeError,
    arena::{CstArena, Dialect, NodeId, ROOT, parse_tree},
    matcher::{Matching, match_trees, semantic_equivalent, symbol},
};

#[derive(Debug)]
pub struct MergeResult {
    pub output: Vec<u8>,
    pub conflicts: Vec<SemanticConflict>,
}

#[derive(Debug, Serialize)]
pub struct SemanticConflict {
    pub kind: &'static str,
    pub symbol: Option<String>,
    pub reason: ConflictReason,
    pub base_range: Option<SourceRange>,
    pub left_range: Option<SourceRange>,
    pub right_range: Option<SourceRange>,
    pub base: Option<String>,
    pub left: Option<String>,
    pub right: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictReason {
    OverlappingEdit,
    DeleteEdit,
    ConcurrentAddition,
    IncompatibleStructure,
    IncompatibleOrder,
    CallTargetAndArguments,
    InvalidInput,
    InvalidResult,
    DuplicateImportBinding,
    DuplicateBinding,
    DuplicateObjectKey,
    NestingLimit,
}

#[derive(Debug, Serialize)]
pub struct SourceRange {
    pub start_byte: usize,
    pub end_byte: usize,
    pub start_line: usize,
    pub end_line: usize,
}

/// Merge UTF-8 TypeScript or TSX source. A conflict is a result with markers and
/// diagnostics. Operational failures are returned as errors.
pub fn merge(
    base: &[u8],
    left: &[u8],
    right: &[u8],
    dialect: Dialect,
) -> Result<MergeResult, MergeError> {
    for input in [base, left, right] {
        if input.len() > MAX_INPUT_BYTES {
            return Err(MergeError::InputTooLarge {
                actual: input.len(),
            });
        }
        std::str::from_utf8(input)?;
    }
    if let Some(output) = select([base, left, right]) {
        let result_tree = parse_tree(output, dialect)?;
        if !result_tree.root_node().has_error()
            || validation::only_inherited_errors(
                parse_tree(base, dialect)?.root_node(),
                base,
                result_tree.root_node(),
                output,
            )
        {
            return Ok(MergeResult {
                output: output.to_vec(),
                conflicts: Vec::new(),
            });
        }
    }

    let arenas = [
        CstArena::parse(base, dialect)?,
        CstArena::parse(left, dialect)?,
        CstArena::parse(right, dialect)?,
    ];
    let invalid_input = arenas.iter().any(|arena| arena.has_errors);
    let too_deep = arenas.iter().any(|arena| arena.node(ROOT).height >= 256);
    let mut engine = Engine {
        sources: &arenas,
        matches: (!invalid_input && !too_deep).then(|| {
            [
                match_trees(&arenas[0], &arenas[1]),
                match_trees(&arenas[0], &arenas[2]),
            ]
        }),
        output: Vec::with_capacity(left.len().max(right.len())),
        conflicts: Vec::new(),
        markers: Vec::new(),
        lines: OnceCell::new(),
        statements: FxHashSet::default(),
        indentation: None,
        newline: if left
            .iter()
            .copied()
            .zip(left.iter().copied().skip(1))
            .any(|p| p == (b'\r', b'\n'))
        {
            b"\r\n"
        } else {
            b"\n"
        },
    };
    let roots = [Some(ROOT); 3];
    if invalid_input {
        engine.conflict(roots, None, ConflictReason::InvalidInput);
    } else if too_deep {
        engine.conflict(roots, None, ConflictReason::NestingLimit);
    } else {
        engine.node(roots, None, 0);
        if engine.conflicts.is_empty()
            && let Some(reason) = validate(&engine.output, dialect, &mut engine.statements)?
        {
            engine.output.clear();
            engine.conflict(roots, None, reason);
        }
    }
    Ok(MergeResult {
        output: if engine.markers.is_empty() {
            engine.output
        } else {
            render_markers(&engine.output, &engine.markers, engine.newline)
        },
        conflicts: engine.conflicts,
    })
}

type Nodes = [Option<NodeId>; 3];

struct Engine<'a, 'src> {
    sources: &'a [CstArena<'src>; 3],
    matches: Option<[Matching; 2]>,
    output: Vec<u8>,
    conflicts: Vec<SemanticConflict>,
    markers: Vec<Marker<'src>>,
    lines: OnceCell<[Vec<usize>; 3]>,
    statements: FxHashSet<(usize, usize, &'static str)>,
    indentation: Option<indentation::Indentation<'src>>,
    newline: &'static [u8],
}

impl<'src> Engine<'_, 'src> {
    fn node(&mut self, ids: Nodes, inherited: Option<&'src [u8]>, depth: usize) {
        let text = self.texts(ids);
        if let Some(side) = selected_side(&text) {
            if let Some(id) = ids[side] {
                self.copy_node(side, id);
            }
            return;
        }
        let name = ids
            .into_iter()
            .enumerate()
            .find_map(|(side, id)| symbol(&self.sources[side], id?))
            .or(inherited);
        let [Some(b), Some(l), Some(r)] = ids else {
            let reason = if ids[0].is_none() {
                ConflictReason::ConcurrentAddition
            } else {
                ConflictReason::DeleteEdit
            };
            self.conflict(ids, name, reason);
            return;
        };
        let ids_all = [b, l, r];
        let nodes = std::array::from_fn::<_, 3, _>(|i| self.sources[i].node(ids_all[i]));
        for (formatted, edited) in [(1, 2), (2, 1)] {
            if nodes[edited].semantic_hash != nodes[0].semantic_hash
                && semantic_equivalent(
                    &self.sources[0],
                    b,
                    &self.sources[formatted],
                    ids_all[formatted],
                )
            {
                self.copy_node(edited, ids_all[edited]);
                return;
            }
        }
        if depth >= 256 {
            self.conflict(ids, name, ConflictReason::NestingLimit);
        } else if nodes.iter().any(|node| node.kind_id != nodes[0].kind_id) {
            self.conflict(ids, name, ConflictReason::IncompatibleStructure);
        } else if nodes[0].kind == "call_expression"
            && self.call_target_and_arguments_changed(ids_all)
        {
            self.conflict(ids, name, ConflictReason::CallTargetAndArguments);
        } else if nodes.iter().all(|node| node.children.is_empty()) && b != ROOT {
            if let [Some(base), Some(left), Some(right)] = text
                && let Some(merged) = merge_leaf(base, left, right)
            {
                self.output.extend_from_slice(&merged);
            } else {
                self.conflict(ids, name, ConflictReason::OverlappingEdit);
            }
        } else if let Some(layout) = sequence::Layout::for_kind(nodes[0].kind)
            .filter(|layout| layout.supports(&self.sources.each_ref(), ids_all))
        {
            if let Err(reason) = self.sequence(ids_all, layout, name, depth) {
                self.conflict(ids, name, reason);
            }
        } else if !(matches!(nodes[0].kind, "function_declaration" | "method_definition")
            && self.function_slots(ids_all, name, depth)
            || self.fixed(ids_all, name, depth))
        {
            self.conflict(ids, name, ConflictReason::IncompatibleStructure);
        }
    }

    fn call_target_and_arguments_changed(&self, ids: [NodeId; 3]) -> bool {
        let changed = |side: usize, field: &str| {
            let base = self.sources[0].field(ids[0], field);
            let other = self.sources[side].field(ids[side], field);
            match (base, other) {
                (Some(base), Some(other)) => {
                    !semantic_equivalent(&self.sources[0], base, &self.sources[side], other)
                }
                _ => base.is_some() != other.is_some(),
            }
        };
        let left_target = changed(1, "function");
        let right_target = changed(2, "function");
        // Argument edits can depend on the original callee's contract.
        match (left_target, right_target) {
            (true, false) => changed(2, "arguments") || changed(2, "type_arguments"),
            (false, true) => changed(1, "arguments") || changed(1, "type_arguments"),
            _ => false,
        }
    }

    fn function_slots(&mut self, ids: [NodeId; 3], name: Option<&'src [u8]>, depth: usize) -> bool {
        let parts = std::array::from_fn(|side| {
            FunctionParts::from_node(&self.sources[side], ids[side], self.span(side, ids[side]))
        });
        let [Some(base), Some(left), Some(right)] = parts else {
            return false;
        };
        let parts = [base, left, right];
        let mut framing: [&[u8]; 5] = [&[]; 5];
        for (index, frame) in framing.iter_mut().enumerate() {
            let chunks = std::array::from_fn(|side| {
                &self.sources[side].source[parts[side].frame[index].clone()]
            });
            *frame = if let Some(chosen) = select(chunks) {
                chosen
            } else if chunks
                .iter()
                .all(|chunk| chunk.iter().all(u8::is_ascii_whitespace))
            {
                trivia(chunks.map(Some))
            } else {
                return false;
            };
        }
        for (slot, frame) in framing[..4].iter().enumerate() {
            self.output.extend_from_slice(frame);
            self.node(
                std::array::from_fn(|side| parts[side].slots[slot]),
                name,
                depth + 1,
            );
        }
        self.output.extend_from_slice(framing[4]);
        true
    }

    fn fixed(&mut self, ids: [NodeId; 3], name: Option<&'src [u8]>, depth: usize) -> bool {
        let children = std::array::from_fn::<_, 3, _>(|i| &self.sources[i].node(ids[i]).children);
        let count = children[0].len();
        if count == 0 || children.iter().any(|side| side.len() != count) {
            return false;
        }
        // Match grammatical slots, even when the expression occupying a field
        // has changed kind. A displaced exact match signals a layout change.
        for position in 0..count {
            let base = self.sources[0].node(children[0][position]);
            for side in 1..3 {
                let id = children[side][position];
                let node = self.sources[side].node(id);
                if node.field != base.field || node.is_named != base.is_named {
                    return false;
                }
                if let Some(matched) = self
                    .matches
                    .as_ref()
                    .and_then(|m| m[side - 1].other(children[0][position]))
                    && matched != id
                    && self.sources[side].node(matched).parent == Some(ids[side])
                    && crate::matcher::equivalent(
                        &self.sources[0],
                        children[0][position],
                        &self.sources[side],
                        matched,
                    )
                {
                    return false;
                }
            }
        }

        let mut cursor = std::array::from_fn::<_, 3, _>(|i| self.span(i, ids[i]).start);
        for position in 0..count {
            let slot = std::array::from_fn::<_, 3, _>(|i| children[i][position]);
            let gaps = std::array::from_fn(|i| {
                self.gap(i, cursor[i], self.sources[i].node(slot[i]).start_byte)
            });
            self.output.extend_from_slice(trivia(gaps));
            self.node(slot.map(Some), name, depth + 1);
            cursor = std::array::from_fn(|i| self.sources[i].node(slot[i]).end_byte);
        }
        let gaps = std::array::from_fn(|i| self.gap(i, cursor[i], self.span(i, ids[i]).end));
        self.output.extend_from_slice(trivia(gaps));
        true
    }

    fn gap(&self, side: usize, start: usize, end: usize) -> Option<&'src [u8]> {
        self.sources[side].source.get(start..end)
    }

    fn copy_node(&mut self, side: usize, id: NodeId) {
        let span = self.span(side, id);
        let arena = &self.sources[side];
        if let Some((from, to)) = self.indentation.and_then(|indent| indent.change(side)) {
            indentation::copy(&mut self.output, arena, id, span, from, to);
        } else {
            self.output.extend_from_slice(&arena.source[span]);
        }
    }

    fn span(&self, side: usize, id: NodeId) -> Range<usize> {
        if id == ROOT {
            0..self.sources[side].source.len()
        } else {
            let node = self.sources[side].node(id);
            node.start_byte..node.end_byte
        }
    }

    fn texts(&self, ids: Nodes) -> [Option<&'src [u8]>; 3] {
        std::array::from_fn(|i| ids[i].map(|id| &self.sources[i].source[self.span(i, id)]))
    }

    fn conflict(&mut self, ids: Nodes, name: Option<&[u8]>, reason: ConflictReason) {
        let text = self.texts(ids);
        let [base, left, right] =
            text.map(|snippet| snippet.map(|s| String::from_utf8_lossy(s).into_owned()));
        let kind = ids
            .into_iter()
            .enumerate()
            .find_map(|(i, id)| Some(self.sources[i].node(id?).kind))
            .unwrap_or("program");
        let lines = self.lines.get_or_init(|| {
            self.sources.each_ref().map(|arena| {
                std::iter::once(0)
                    .chain(
                        arena
                            .source
                            .iter()
                            .enumerate()
                            .filter_map(|(i, &byte)| (byte == b'\n').then_some(i + 1)),
                    )
                    .collect()
            })
        });
        let [base_range, left_range, right_range] = std::array::from_fn(|i| {
            let span = self.span(i, ids[i]?);
            let last = span.end.saturating_sub(1).max(span.start);
            Some(SourceRange {
                start_byte: span.start,
                end_byte: span.end,
                start_line: lines[i].partition_point(|&start| start <= span.start),
                end_line: lines[i].partition_point(|&start| start <= last),
            })
        });
        self.conflicts.push(SemanticConflict {
            kind,
            symbol: name.map(|s| String::from_utf8_lossy(s).into_owned()),
            reason,
            base_range,
            left_range,
            right_range,
            base,
            left,
            right,
        });
        let start = self.output.len();
        self.output.extend_from_slice(text[1].unwrap_or_default());
        self.markers.push(Marker {
            range: start..self.output.len(),
            right: text[2].unwrap_or_default(),
        });
    }
}

struct FunctionParts {
    slots: [Option<NodeId>; 4],
    frame: [Range<usize>; 5],
}

impl FunctionParts {
    fn from_node(arena: &CstArena<'_>, id: NodeId, span: Range<usize>) -> Option<Self> {
        let name = arena.field(id, "name")?;
        let parameters = arena.field(id, "parameters")?;
        let return_type = arena.field(id, "return_type");
        let body = arena.field(id, "body")?;
        let slots = [Some(name), Some(parameters), return_type, Some(body)];
        let mut frame = std::array::from_fn(|_| 0..0);
        let mut cursor = span.start;
        for (gap, slot) in frame.iter_mut().zip(slots) {
            if let Some(slot) = slot {
                let child = arena.node(slot);
                if cursor > child.start_byte || child.end_byte > span.end {
                    return None;
                }
                *gap = cursor..child.start_byte;
                cursor = child.end_byte;
            } else {
                *gap = cursor..cursor;
            }
        }
        frame[4] = cursor..span.end;
        Some(Self { slots, frame })
    }
}

struct Marker<'a> {
    range: Range<usize>,
    right: &'a [u8],
}

fn render_markers(preview: &[u8], markers: &[Marker<'_>], newline: &[u8]) -> Vec<u8> {
    // Keep the statement on one line when a user accepts either side of
    // an inline conflict. Diagnostics still point to the exact CST slices.
    let mut output = Vec::with_capacity(preview.len());
    let mut copied = 0;
    let mut first = 0;
    while let Some(marker) = markers.get(first) {
        let start = preview[copied..marker.range.start]
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(copied, |offset| copied + offset + 1);
        let mut end = marker_line_end(preview, &marker.range);
        let mut after = first + 1;
        while let Some(next) = markers.get(after) {
            if next.range.start >= end && next.range.start != marker.range.start {
                break;
            }
            if next.range.end > end {
                end = marker_line_end(preview, &next.range);
            }
            after += 1;
        }

        output.extend_from_slice(&preview[copied..start]);
        push_marker_line(&mut output, b"<<<<<<< ours", newline);
        output.extend_from_slice(&preview[start..end]);
        push_marker_line(&mut output, b"=======", newline);
        let mut cursor = start;
        for marker in &markers[first..after] {
            output.extend_from_slice(&preview[cursor..marker.range.start]);
            output.extend_from_slice(marker.right);
            cursor = marker.range.end;
        }
        output.extend_from_slice(&preview[cursor..end]);
        push_marker_line(&mut output, b">>>>>>> theirs", newline);
        copied = end;
        first = after;
    }
    output.extend_from_slice(&preview[copied..]);
    output
}

fn marker_line_end(preview: &[u8], range: &Range<usize>) -> usize {
    if !range.is_empty() && preview[range.end - 1] == b'\n' {
        return range.end;
    }
    preview[range.end..]
        .iter()
        .position(|&byte| byte == b'\n')
        .map_or(preview.len(), |offset| range.end + offset + 1)
}

fn push_marker_line(output: &mut Vec<u8>, marker: &[u8], newline: &[u8]) {
    if !output.is_empty() && !output.ends_with(b"\n") {
        output.extend_from_slice(newline);
    }
    output.extend_from_slice(marker);
    output.extend_from_slice(newline);
}

fn validate(
    output: &[u8],
    dialect: Dialect,
    statements: &mut FxHashSet<(usize, usize, &'static str)>,
) -> Result<Option<ConflictReason>, MergeError> {
    let tree = parse_tree(output, dialect)?;
    let root = tree.root_node();
    if root.has_error() {
        return Ok(Some(ConflictReason::InvalidResult));
    }
    if has_duplicate_import_binding(root, output) {
        return Ok(Some(ConflictReason::DuplicateImportBinding));
    }
    if validation::has_duplicate_binding(root, output) {
        return Ok(Some(ConflictReason::DuplicateBinding));
    }
    // A valid parse can still join two intended statements through ASI.
    let mut cursor = tree.walk();
    let mut parents = Vec::new();
    while !statements.is_empty() {
        let node = cursor.node();
        if node.is_named()
            && let Some(&kind) = parents.last()
        {
            statements.remove(&(node.start_byte(), node.end_byte(), kind));
        }
        if cursor.goto_first_child() {
            parents.push(node.kind());
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok((!statements.is_empty()).then_some(ConflictReason::InvalidResult));
            }
            parents.pop();
        }
    }
    Ok(None)
}

fn has_duplicate_import_binding(root: tree_sitter::Node<'_>, source: &[u8]) -> bool {
    let mut imports = root.walk();
    let mut bindings = FxHashSet::default();
    for import in root
        .named_children(&mut imports)
        .filter(|node| node.kind() == "import_statement")
    {
        let mut clauses = import.walk();
        for clause in import
            .named_children(&mut clauses)
            .filter(|node| matches!(node.kind(), "import_clause" | "import_require_clause"))
        {
            let mut pending = vec![clause];
            while let Some(node) = pending.pop() {
                let binding = match node.kind() {
                    "identifier" => Some(node),
                    "import_specifier" => node
                        .child_by_field_name("alias")
                        .or_else(|| node.child_by_field_name("name")),
                    "import_clause"
                    | "import_require_clause"
                    | "named_imports"
                    | "namespace_import" => {
                        pending.extend(node.named_children(&mut node.walk()));
                        None
                    }
                    _ => None,
                };
                if let Some(binding) = binding
                    && !bindings.insert(&source[binding.byte_range()])
                {
                    return true;
                }
            }
        }
    }
    false
}

fn select<T: Copy + Eq>(values: [T; 3]) -> Option<T> {
    selected_side(&values).map(|side| values[side])
}

fn selected_side<T: Eq>([base, left, right]: &[T; 3]) -> Option<usize> {
    if left == right || right == base {
        Some(1)
    } else if left == base {
        Some(2)
    } else {
        None
    }
}

fn trivia(gaps: [Option<&[u8]>; 3]) -> &[u8] {
    select(gaps)
        .flatten()
        .or(gaps[1])
        .or(gaps[2])
        .or(gaps[0])
        .unwrap_or_default()
}

#[derive(PartialEq, Eq)]
struct Edit<'a> {
    range: Range<usize>,
    replacement: Vec<&'a [u8]>,
}

fn leaf_edits<'a>(base: &'a [u8], changed: &'a [u8]) -> Vec<Edit<'a>> {
    let input = InternedInput::new(base, changed);
    let diff = Diff::compute(Algorithm::Histogram, &input);
    diff.hunks()
        .map(|hunk| Edit {
            range: hunk.before.start as usize..hunk.before.end as usize,
            replacement: input.after[hunk.after.start as usize..hunk.after.end as usize]
                .iter()
                .map(|&token| input.interner[token])
                .collect(),
        })
        .collect()
}

fn merge_leaf(base: &[u8], left: &[u8], right: &[u8]) -> Option<Vec<u8>> {
    let original: Vec<_> = byte_lines(base).collect();
    let mut left = leaf_edits(base, left).into_iter().peekable();
    let mut right = leaf_edits(base, right).into_iter().peekable();
    let mut output = Vec::with_capacity(base.len());
    let mut cursor = 0;
    while left.peek().is_some() || right.peek().is_some() {
        let edit = match (left.peek(), right.peek()) {
            (Some(l), Some(r)) if l == r => {
                right.next();
                left.next()?
            }
            (Some(l), Some(r)) if l.range.start == r.range.start => return None,
            (Some(l), Some(r)) if l.range.start < r.range.start => {
                if l.range.end > r.range.start {
                    return None;
                }
                left.next()?
            }
            (Some(l), Some(r)) => {
                if r.range.end > l.range.start {
                    return None;
                }
                right.next()?
            }
            (Some(_), None) => left.next()?,
            (None, Some(_)) => right.next()?,
            (None, None) => break,
        };
        for line in &original[cursor..edit.range.start] {
            output.extend_from_slice(line);
        }
        for line in edit.replacement {
            output.extend_from_slice(line);
        }
        cursor = edit.range.end;
    }
    for line in &original[cursor..] {
        output.extend_from_slice(line);
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_non_overlapping_line_edits_in_a_comment() -> Result<(), MergeError> {
        let base = b"/*\r\n * first\r\n * second\r\n */\r\n";
        let left = b"/*\r\n * one\r\n * second\r\n */\r\n";
        let right = b"/*\r\n * first\r\n * two\r\n */\r\n";
        let result = merge(base, left, right, Dialect::TypeScript)?;
        assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
        assert_eq!(result.output, b"/*\r\n * one\r\n * two\r\n */\r\n");
        Ok(())
    }

    #[test]
    fn combines_members_and_preserves_the_original_value() -> Result<(), MergeError> {
        let base = b"const x = { a:  1 };\n";
        let left = b"const x = { a:  1, z: 3 };\n";
        let right = b"const x = { a:  1, b: 2 };\n";
        let result = merge(base, left, right, Dialect::TypeScript)?;
        assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
        assert_eq!(result.output, b"const x = { a:  1, b: 2, z: 3 };\n");
        Ok(())
    }

    #[test]
    fn concurrent_values_for_one_member_conflict() -> Result<(), MergeError> {
        let result = merge(
            b"const x = {};\n",
            b"const x = { a: 1 };\n",
            b"const x = { a: 2 };\n",
            Dialect::TypeScript,
        )?;
        assert_eq!(result.conflicts.len(), 1);
        assert_eq!(result.conflicts[0].symbol.as_deref(), Some("a"));
        assert_eq!(result.conflicts[0].base, None);
        Ok(())
    }
}
