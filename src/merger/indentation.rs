use std::ops::Range;

use crate::arena::{CstArena, NodeId};

#[derive(Clone, Copy)]
pub(super) struct Indentation<'a> {
    pub(super) original: [Option<&'a [u8]>; 3],
    pub(super) target: &'a [u8],
}

impl<'a> Indentation<'a> {
    pub(super) fn change(self, side: usize) -> Option<(&'a [u8], &'a [u8])> {
        let original = self.original[side]?;
        (original != self.target).then_some((original, self.target))
    }
}

pub(super) fn at(source: &[u8], start: usize) -> Option<&[u8]> {
    let prefix = &source[..start];
    let width = prefix
        .iter()
        .rev()
        .take_while(|&&byte| matches!(byte, b' ' | b'\t'))
        .count();
    let line_start = start - width;
    (line_start == 0 || prefix[line_start - 1] == b'\n').then_some(&prefix[line_start..])
}

pub(super) fn copy(
    output: &mut Vec<u8>,
    arena: &CstArena<'_>,
    id: NodeId,
    span: Range<usize>,
    original: &[u8],
    target: &[u8],
) {
    let raw = &arena.source[span.clone()];
    if !raw.contains(&b'\n') {
        output.extend_from_slice(raw);
        return;
    }
    let mut protected = Vec::new();
    let mut cursor = id;
    while cursor < arena.node(id).subtree_end {
        let node = arena.node(cursor);
        if matches!(
            node.kind,
            "string" | "template_string" | "comment" | "regex" | "jsx_text"
        ) {
            protected.push(node.start_byte..node.end_byte);
            cursor = node.subtree_end;
        } else {
            cursor += 1;
        }
    }

    let mut offset = span.start;
    let mut protected = protected.into_iter().peekable();
    for line in raw.split_inclusive(|&byte| byte == b'\n') {
        while protected.peek().is_some_and(|range| range.end <= offset) {
            protected.next();
        }
        if offset != span.start
            && !protected.peek().is_some_and(|range| range.start <= offset)
            && let Some(rest) = line.strip_prefix(original)
            && rest.iter().any(|&byte| !byte.is_ascii_whitespace())
        {
            output.extend_from_slice(target);
            output.extend_from_slice(rest);
        } else {
            output.extend_from_slice(line);
        }
        offset += line.len();
    }
}
