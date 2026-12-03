use std::borrow::Cow;

use rustc_hash::{FxHashMap, FxHashSet};
use tree_sitter::Node;

pub(super) fn only_inherited_errors(
    base: Node<'_>,
    base_source: &[u8],
    selected: Node<'_>,
    selected_source: &[u8],
) -> bool {
    if !base.has_error() {
        return false;
    }
    let mut inherited = FxHashMap::default();
    for (index, node) in error_nodes(base).enumerate() {
        if index == 128 {
            return false;
        }
        *inherited
            .entry(error_site(node, base_source))
            .or_insert(0usize) += 1;
    }
    error_nodes(selected).all(|node| {
        let Some(remaining) = inherited.get_mut(&error_site(node, selected_source)) else {
            return false;
        };
        if *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        true
    })
}

fn error_nodes(root: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut pending = vec![root];
    std::iter::from_fn(move || {
        while let Some(node) = pending.pop() {
            pending.extend(
                node.children(&mut node.walk())
                    .filter(|child| child.has_error()),
            );
            if node.is_error() || node.is_missing() {
                return Some(node);
            }
        }
        None
    })
}

fn error_site<'src>(
    node: Node<'_>,
    source: &'src [u8],
) -> (&'static str, bool, usize, usize, &'src [u8]) {
    let start = node.start_byte();
    let end = node.end_byte();
    let line_start = start - node.start_position().column;
    let line_end = source[end..]
        .iter()
        .position(|&byte| byte == b'\n')
        .map_or(source.len(), |pos| end + pos);
    (
        node.kind(),
        node.is_missing(),
        start - line_start,
        end - line_start,
        &source[line_start..line_end],
    )
}

pub(super) fn has_duplicate_binding(root: Node<'_>, source: &[u8]) -> bool {
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if matches!(node.kind(), "program" | "statement_block") && scope_has_duplicate(node, source)
        {
            return true;
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return false;
            }
        }
    }
}

#[derive(Default)]
struct Bindings<'src> {
    lexical: FxHashSet<Cow<'src, str>>,
    ordinary: FxHashSet<Cow<'src, str>>,
}

impl<'src> Bindings<'src> {
    fn insert(&mut self, node: Node<'_>, source: &'src [u8], lexical: bool) -> bool {
        let Ok(raw) = node.utf8_text(source) else {
            return false;
        };
        let name = if raw.contains('\\') {
            let Some(decoded) = decode_key(raw).and_then(|value| String::from_utf16(&value).ok())
            else {
                return false;
            };
            Cow::Owned(decoded)
        } else {
            Cow::Borrowed(raw)
        };
        if lexical {
            self.ordinary.contains(&name) || !self.lexical.insert(name)
        } else {
            let duplicate = self.lexical.contains(&name);
            self.ordinary.insert(name);
            duplicate
        }
    }
}

fn scope_has_duplicate(scope: Node<'_>, source: &[u8]) -> bool {
    let mut bindings = Bindings::default();
    if let Some(parent) = scope.parent()
        && parent.child_by_field_name("body") == Some(scope)
        && let Some(parameters) = parent
            .child_by_field_name("parameters")
            .or_else(|| parent.child_by_field_name("parameter"))
        && pattern_has_duplicate(parameters, &mut bindings, source, false)
    {
        return true;
    }
    scope.named_children(&mut scope.walk()).any(|node| {
        let declaration = if node.kind() == "export_statement" {
            let Some(declaration) = node.child_by_field_name("declaration") else {
                return false;
            };
            declaration
        } else {
            node
        };
        match declaration.kind() {
            "lexical_declaration" | "variable_declaration" => {
                let lexical = declaration.kind() == "lexical_declaration";
                declaration
                    .named_children(&mut declaration.walk())
                    .filter(|child| child.kind() == "variable_declarator")
                    .filter_map(|child| child.child_by_field_name("name"))
                    .any(|name| pattern_has_duplicate(name, &mut bindings, source, lexical))
            }
            "class_declaration" | "function_declaration" | "generator_function_declaration" => {
                declaration.child_by_field_name("name").is_some_and(|name| {
                    bindings.insert(name, source, declaration.kind() == "class_declaration")
                })
            }
            "import_statement" => import_has_duplicate(declaration, &mut bindings, source),
            _ => false,
        }
    })
}

fn import_has_duplicate<'src>(
    import: Node<'_>,
    bindings: &mut Bindings<'src>,
    source: &'src [u8],
) -> bool {
    if has_type_keyword(import) {
        return false;
    }
    let mut pending: Vec<_> = import
        .named_children(&mut import.walk())
        .filter(|child| matches!(child.kind(), "import_clause" | "import_require_clause"))
        .collect();
    while let Some(node) = pending.pop() {
        let binding = match node.kind() {
            "identifier" => Some(node),
            "import_specifier" if !has_type_keyword(node) => node
                .child_by_field_name("alias")
                .or_else(|| node.child_by_field_name("name")),
            "import_clause" | "import_require_clause" | "named_imports" | "namespace_import" => {
                pending.extend(node.named_children(&mut node.walk()));
                None
            }
            _ => None,
        };
        if binding.is_some_and(|name| bindings.insert(name, source, true)) {
            return true;
        }
    }
    false
}

fn has_type_keyword(node: Node<'_>) -> bool {
    node.children(&mut node.walk())
        .any(|child| !child.is_named() && child.kind() == "type")
}

fn pattern_has_duplicate<'src>(
    pattern: Node<'_>,
    bindings: &mut Bindings<'src>,
    source: &'src [u8],
    lexical: bool,
) -> bool {
    let field = match pattern.kind() {
        "identifier" | "shorthand_property_identifier_pattern" => {
            return bindings.insert(pattern, source, lexical);
        }
        "required_parameter" | "optional_parameter" => "pattern",
        "assignment_pattern" | "object_assignment_pattern" => "left",
        "pair_pattern" => "value",
        "array_pattern" | "object_pattern" | "formal_parameters" | "rest_pattern" => {
            return pattern
                .named_children(&mut pattern.walk())
                .any(|child| pattern_has_duplicate(child, bindings, source, lexical));
        }
        _ => return false,
    };
    pattern
        .child_by_field_name(field)
        .or_else(|| pattern.child_by_field_name("name"))
        .is_some_and(|child| pattern_has_duplicate(child, bindings, source, lexical))
}

pub(super) fn decode_key(text: &str) -> Option<Vec<u16>> {
    let text = if let Some(b'\'' | b'"') = text.as_bytes().first() {
        text.get(1..text.len().checked_sub(1)?)?
    } else {
        text
    };
    let mut input = text.chars().peekable();
    let mut key = Vec::with_capacity(text.len());
    while let Some(c) = input.next() {
        let decoded = if c == '\\' {
            match input.next()? {
                'u' if input.next_if_eq(&'{').is_some() => {
                    let mut value = 0u32;
                    let mut digit = input.next()?.to_digit(16)?;
                    loop {
                        value = value.checked_mul(16)?.checked_add(digit)?;
                        let next = input.next()?;
                        if next == '}' {
                            break;
                        }
                        digit = next.to_digit(16)?;
                    }
                    char::from_u32(value)?
                }
                'u' => {
                    key.push(hex_digits(&mut input, 4)?);
                    continue;
                }
                'x' => char::from_u32(u32::from(hex_digits(&mut input, 2)?))?,
                '0' if !input.peek().is_some_and(char::is_ascii_digit) => '\0',
                '0'..='7' => return None,
                'b' => '\u{8}',
                'f' => '\u{c}',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'v' => '\u{b}',
                '\r' => {
                    input.next_if_eq(&'\n');
                    continue;
                }
                '\n' | '\u{2028}' | '\u{2029}' => continue,
                escaped => escaped,
            }
        } else {
            c
        };
        key.extend_from_slice(decoded.encode_utf16(&mut [0; 2]));
    }
    Some(key)
}

fn hex_digits(input: &mut impl Iterator<Item = char>, count: usize) -> Option<u16> {
    (0..count).try_fold(0, |value, _| {
        Some((value << 4) | input.next()?.to_digit(16)? as u16)
    })
}
