use std::{
    fs, io,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

use semantic_merge::{
    arena::{CstArena, Dialect},
    merger::merge,
};
use serde_json::{Value, json};

type TestResult = Result<(), Box<dyn std::error::Error>>;

static NEXT_CASE: AtomicU64 = AtomicU64::new(0);

struct Case(PathBuf);

impl Case {
    fn new(base: &str, left: &str, right: &str) -> io::Result<Self> {
        let case = loop {
            let id = NEXT_CASE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("semantic-merge-test-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        };
        for (name, text) in [("base", base), ("ours", left), ("theirs", right)] {
            fs::write(case.0.join(name), text)?;
        }
        Ok(case)
    }

    fn merge(&self, args: &[&str]) -> io::Result<Output> {
        Command::new(env!("CARGO_BIN_EXE_semantic-merge"))
            .current_dir(&self.0)
            .args(["merge", "base", "ours", "theirs"])
            .args(args)
            .output()
    }

    fn read(&self, file: &str) -> io::Result<String> {
        fs::read_to_string(self.0.join(file))
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn status(output: &Output, expected: i32) {
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn concurrent_imports_at_the_same_anchor() -> TestResult {
    let base = "import { a } from './a';\n\nconst  value = a; // original\n";
    let left =
        "import { a } from './a';\nimport { b } from './b';\n\nconst  value = a; // original\n";
    let right =
        "import { a } from './a';\nimport { c } from './c';\n\nconst  value = a; // original\n";
    let case = Case::new(base, left, right)?;
    let result = case.merge(&["--output", "merged.ts", "--json-conflicts"])?;
    status(&result, 0);
    assert_eq!(serde_json::from_slice::<Value>(&result.stdout)?, json!([]));
    assert_eq!(
        case.read("merged.ts")?,
        "import { a } from './a';\nimport { b } from './b';\nimport { c } from './c';\n\nconst  value = a; // original\n"
    );
    assert_eq!(case.read("ours")?, left);
    Ok(())
}

#[test]
fn moved_function_receives_the_other_branchs_edit() -> TestResult {
    let base = "function calc() {\n  return 4 + 1;\n}\n\nconst  tail = 7; // keep\n";
    let left = "const  tail = 7; // keep\n\nfunction calc() {\n  return 4 + 1;\n}\n";
    let right = "function calc() {\n  return 4 + 2;\n}\n\nconst  tail = 7; // keep\n";
    let case = Case::new(base, left, right)?;
    let result = case.merge(&["--json-conflicts"])?;
    status(&result, 0);
    assert_eq!(serde_json::from_slice::<Value>(&result.stdout)?, json!([]));
    assert_eq!(
        case.read("ours")?,
        "const  tail = 7; // keep\n\nfunction calc() {\n  return 4 + 2;\n}\n"
    );
    Ok(())
}

#[test]
fn semantic_conflict_writes_markers_and_structured_json() -> TestResult {
    let base = "function calc() {\n  return 1;\n}\n";
    let left = "function calc() {\n  return 2;\n}\n";
    let right = "function calc() {\n  return 3;\n}\n";
    let case = Case::new(base, left, right)?;
    let result = case.merge(&["--json-conflicts"])?;
    status(&result, 1);
    let merged = case.read("ours")?;
    let expected = [
        "<<<<<<< ours",
        "  return 2;",
        "=======",
        "  return 3;",
        ">>>>>>> theirs",
    ];
    let lines: Vec<_> = merged.lines().collect();
    assert!(
        lines.windows(expected.len()).any(|chunk| chunk == expected),
        "{merged}"
    );
    let start = base.find('1').ok_or("base value missing")?;
    let range = json!({
        "start_byte": start, "end_byte": start + 1,
        "start_line": 2, "end_line": 2
    });
    let conflicts: Value = serde_json::from_slice(&result.stdout)?;
    assert_eq!(
        conflicts,
        json!([{
            "kind": "number", "symbol": "calc", "reason": "overlapping_edit",
            "base": "1", "left": "2", "right": "3",
            "base_range": range, "left_range": range, "right_range": range
        }])
    );
    Ok(())
}

#[test]
fn git_path_selects_tsx_for_extensionless_temporary_files() -> TestResult {
    let base = "const view = <div a={1} b={2} />;\n";
    let left = "const view = <div a={3} b={2} />;\n";
    let right = "const view = <div a={1} b={4} />;\n";
    let case = Case::new(base, left, right)?;
    let result = case.merge(&["--path", "ui/my view.tsx", "--json-conflicts"])?;
    status(&result, 0);
    assert_eq!(case.read("ours")?, "const view = <div a={3} b={4} />;\n");
    Ok(())
}

#[test]
fn merges_named_imports_and_interface_members() -> TestResult {
    let base = b"import { a } from 'pkg';\ninterface T { a: number }\n";
    let left = b"import { a, c } from 'pkg';\ninterface T { a: number; c: boolean }\n";
    let right = b"import { a, b } from 'pkg';\ninterface T { a: number; b: string }\n";
    let result = merge(base, left, right, Dialect::TypeScript)?;
    assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
    assert_eq!(
        result.output,
        b"import { a, b, c } from 'pkg';\ninterface T { a: number; b: string; c: boolean }\n"
    );
    Ok(())
}

#[test]
fn init_prints_driver_and_attribute_snippets() -> TestResult {
    let result = Command::new(env!("CARGO_BIN_EXE_semantic-merge"))
        .arg("init")
        .output()?;
    status(&result, 0);
    let config = String::from_utf8(result.stdout)?;
    assert!(config.contains("*.ts merge=semantic-merge\n*.tsx merge=semantic-merge\n"));
    assert!(config.contains("driver = semantic-merge merge %O %A %B --path=%P"));
    Ok(())
}

#[test]
fn same_set_member_inserted_in_different_places_is_deduplicated() -> TestResult {
    let base = b"const x = { a: 1, c: 3 };\n";
    let left = b"const x = { a: 1, b: 2, c: 3 };\n";
    let right = b"const x = { a: 1, c: 3, b: 2 };\n";
    let result = merge(base, left, right, Dialect::TypeScript)?;
    assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
    assert_eq!(result.output, left);
    Ok(())
}

#[test]
fn syntactically_valid_statement_fusion_is_rejected() -> TestResult {
    let base = b"a\nb;\nc;\n";
    let left = b"a\nc;\n";
    let right = b"a\nb;\n(c);\n";
    let result = merge(base, left, right, Dialect::TypeScript)?;
    assert_eq!(result.conflicts.len(), 1);
    assert_eq!(
        serde_json::to_value(&result.conflicts[0])?["reason"],
        "invalid_result"
    );
    Ok(())
}

#[test]
fn moved_exported_class_receives_a_method_edit() -> TestResult {
    let base = b"export class Calc { value() { return 1; } }\nexport const tail = 0;\n";
    let left = b"export const tail = 0;\nexport class Calc { value() { return 1; } }\n";
    let right = b"export class Calc { value() { return 2; } }\nexport const tail = 0;\n";
    let result = merge(base, left, right, Dialect::TypeScript)?;
    assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
    assert_eq!(
        result.output,
        b"export const tail = 0;\nexport class Calc { value() { return 2; } }\n"
    );
    Ok(())
}

#[test]
fn keeps_conflicting_leaves_on_one_line_in_the_same_marker_block() -> TestResult {
    let result = merge(
        b"function calc() { return 1 + 2; }\n",
        b"function calc() { return 3 + 4; }\n",
        b"function calc() { return 5 + 6; }\n",
        Dialect::TypeScript,
    )?;
    assert_eq!(result.conflicts.len(), 2);
    assert_eq!(
        String::from_utf8(result.output)?,
        "<<<<<<< ours\nfunction calc() { return 3 + 4; }\n=======\nfunction calc() { return 5 + 6; }\n>>>>>>> theirs\n"
    );
    Ok(())
}

#[test]
fn fails_closed_when_a_move_reverses_an_insertion_gap() -> TestResult {
    let base = b"start();\nfinish();\n";
    let left = b"finish();\nstart();\n";
    let right = b"start();\nbetween();\nfinish();\n";
    let result = merge(base, left, right, Dialect::TypeScript)?;
    assert_eq!(result.conflicts.len(), 1);
    assert_eq!(
        serde_json::to_value(&result.conflicts[0])?["reason"],
        "incompatible_order"
    );
    Ok(())
}

#[test]
fn refuses_to_choose_an_order_for_side_effect_imports() -> TestResult {
    let result = merge(
        b"",
        b"import './setup';\n",
        b"import './plugin';\n",
        Dialect::TypeScript,
    )?;
    assert_eq!(result.conflicts.len(), 1);
    assert_eq!(
        serde_json::to_value(&result.conflicts[0])?["reason"],
        "concurrent_addition"
    );
    Ok(())
}

#[test]
fn refuses_to_reorder_effectful_object_initializers() -> TestResult {
    let result = merge(
        b"const options = {};\n",
        b"const options = { a: first() };\n",
        b"const options = { b: second() };\n",
        Dialect::TypeScript,
    )?;
    assert_eq!(result.conflicts.len(), 1);
    assert_eq!(
        serde_json::to_value(&result.conflicts[0])?["reason"],
        "concurrent_addition"
    );
    Ok(())
}

#[test]
fn reports_duplicate_import_bindings_from_different_packages() -> TestResult {
    let result = merge(
        b"export {};\n",
        b"import bind from './a';\nexport {};\n",
        b"import { api as bind } from './b';\nexport {};\n",
        Dialect::TypeScript,
    )?;
    assert_eq!(result.conflicts.len(), 1);
    assert_eq!(
        serde_json::to_value(&result.conflicts[0])?["reason"],
        "duplicate_import_binding"
    );
    Ok(())
}

#[test]
fn reports_lexical_binding_collisions_introduced_by_merge() -> TestResult {
    for (base, left, right) in [
        (
            "export const anchor = 0;\n",
            "import shared from './dep.js';\nexport const anchor = 0;\n",
            "export const anchor = 0;\nconst shared = 1;\n",
        ),
        (
            "function total(items: number[]) {\n  return items.length;\n}\n",
            "function total(items: number[], taxRate: number) {\n  return items.length;\n}\n",
            "function total(items: number[]) {\n  const taxRate = 1;\n  return items.length + taxRate;\n}\n",
        ),
    ] {
        let case = Case::new(base, left, right)?;
        let result = case.merge(&["--json-conflicts"])?;
        status(&result, 1);
        let conflicts: Value = serde_json::from_slice(&result.stdout)?;
        assert_eq!(conflicts[0]["reason"], "duplicate_binding");
        assert!(case.read("ours")?.contains("<<<<<<<"));
    }
    Ok(())
}

#[test]
fn allows_lexical_shadowing_in_a_nested_block() -> TestResult {
    let result = merge(
        b"function run() {\n  return 1;\n}\n",
        b"function run(taxRate: number) {\n  return 1;\n}\n",
        b"function run() {\n  if (true) {\n    const taxRate = 2;\n    return taxRate;\n  }\n  return 1;\n}\n",
        Dialect::TypeScript,
    )?;
    assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
    assert!(String::from_utf8(result.output)?.contains("run(taxRate: number)"));
    Ok(())
}

#[test]
fn reports_new_equal_object_keys_from_different_insertion_gaps() -> TestResult {
    let base = "export const values = {a: 0, b: 0};\n";
    let left = "export const values = {x: 1, a: 0, b: 0};\n";
    let right = "export const values = {a: 0, b: 0, \"\\u0078\": 2};\n";
    let case = Case::new(base, left, right)?;
    let result = case.merge(&["--json-conflicts"])?;
    status(&result, 1);
    let conflicts: Value = serde_json::from_slice(&result.stdout)?;
    assert_eq!(conflicts[0]["reason"], "duplicate_object_key");
    assert_eq!(conflicts[0]["kind"], "object");
    assert!(case.read("ours")?.contains("<<<<<<<"));
    Ok(())
}

#[test]
fn one_sided_edit_can_keep_an_unchanged_import_type_parser_error() -> TestResult {
    let base = "type Lines = import(\"shiki\").IThemedToken[][]\n\nconst n = 1;\n";
    let right = "// New header.\ntype Lines = import(\"shiki\").IThemedToken[][]\n\nconst n = 2;\n";
    assert!(CstArena::parse(base.as_bytes(), Dialect::TypeScript)?.has_errors);
    let case = Case::new(base, base, right)?;
    let result = case.merge(&["--json-conflicts"])?;
    status(&result, 0);
    assert_eq!(serde_json::from_slice::<Value>(&result.stdout)?, json!([]));
    assert_eq!(case.read("ours")?, right);

    let invalid = "type Lines = import(\"shiki\").IThemedToken[][]\n\nconst n = ;\n";
    let case = Case::new(base, base, invalid)?;
    let result = case.merge(&["--json-conflicts"])?;
    status(&result, 1);
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout)?[0]["reason"],
        "invalid_input"
    );
    Ok(())
}

#[test]
fn invalid_one_sided_input_does_not_report_success() -> TestResult {
    let base = "const x = 1;\n";
    let case = Case::new(base, base, "const x = ;\n")?;
    let result = case.merge(&["--json-conflicts"])?;
    status(&result, 1);
    let conflicts: Value = serde_json::from_slice(&result.stdout)?;
    assert_eq!(conflicts[0]["reason"], "invalid_input");
    Ok(())
}

#[test]
fn cli_rejects_oversized_input_without_replacing_ours() -> TestResult {
    let case = Case::new("", "const x = 1;\n", "")?;
    fs::File::options()
        .write(true)
        .open(case.0.join("theirs"))?
        .set_len((semantic_merge::MAX_INPUT_BYTES + 1) as u64)?;
    let result = case.merge(&["--json-conflicts"])?;
    status(&result, 129);
    assert!(String::from_utf8_lossy(&result.stderr).contains("input limit"));
    assert_eq!(case.read("ours")?, "const x = 1;\n");
    Ok(())
}

#[test]
fn cli_distinguishes_invalid_arguments_from_merge_conflicts() -> TestResult {
    let case = Case::new("", "", "")?;
    status(&case.merge(&["--not-an-option"])?, 129);
    status(&case.merge(&["--help"])?, 0);
    Ok(())
}

#[test]
fn concurrent_imports_keep_precedence_established_by_each_branch() -> TestResult {
    let result = merge(
        b"",
        b"import { z } from './z';\nimport { a } from './a';\n",
        b"import { m } from './m';\n",
        Dialect::TypeScript,
    )?;
    assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
    assert_eq!(
        result.output,
        b"import { m } from './m';\nimport { z } from './z';\nimport { a } from './a';\n"
    );
    Ok(())
}

#[test]
#[ignore = "requires Git and permission to launch its merge-driver shell"]
fn real_git_invokes_the_driver_for_tsx_and_reports_conflicts() -> TestResult {
    let case = Case::new("", "", "")?;
    let git = |args: &[&str]| -> io::Result<Output> {
        Command::new("git")
            .current_dir(&case.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", case.0.join("empty-global-config"))
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .args(args)
            .output()
    };
    let git_ok = |args: &[&str]| -> io::Result<()> {
        let result = git(args)?;
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        Ok(())
    };
    git_ok(&["init", "-q", "-b", "main"])?;
    git_ok(&["config", "user.name", "Merge Integration Test"])?;
    git_ok(&["config", "user.email", "merge-test@example.invalid"])?;
    git_ok(&["config", "core.autocrlf", "false"])?;
    git_ok(&["config", "commit.gpgsign", "false"])?;
    git_ok(&["config", "core.hooksPath", "disabled-hooks"])?;

    let init = Command::new(env!("CARGO_BIN_EXE_semantic-merge"))
        .arg("init")
        .output()?;
    status(&init, 0);
    let config = String::from_utf8(init.stdout)?;
    let attributes: Vec<_> = config
        .lines()
        .filter(|line| line.starts_with("*.ts"))
        .collect();
    fs::write(case.0.join(".gitattributes"), attributes.join("\n") + "\n")?;
    let driver = config
        .lines()
        .find_map(|line| line.trim().strip_prefix("driver = semantic-merge "))
        .ok_or("driver snippet missing")?;
    let executable = env!("CARGO_BIN_EXE_semantic-merge");
    let executable = if cfg!(windows) {
        executable.replace('\\', "/")
    } else {
        executable.to_owned()
    };
    let executable = executable.replace('\'', "'\\''");
    let command = format!("'{executable}' {driver}");
    git_ok(&["config", "merge.semantic-merge.driver", &command])?;

    let filename = "-ui view.tsx";
    let write = |data: &str| fs::write(case.0.join(filename), data);
    write("const view = <div a={1} b={2} />;\n")?;
    git_ok(&["add", "--", ".gitattributes", filename])?;
    git_ok(&["commit", "-qm", "base"])?;
    git_ok(&["branch", "theirs"])?;
    write("const view = <div a={3} b={2} />;\n")?;
    git_ok(&["commit", "-qam", "ours"])?;
    git_ok(&["switch", "-q", "theirs"])?;
    write("const view = <div a={1} b={4} />;\n")?;
    git_ok(&["commit", "-qam", "theirs"])?;
    git_ok(&["switch", "-q", "main"])?;
    git_ok(&["merge", "--no-edit", "theirs"])?;
    assert_eq!(case.read(filename)?, "const view = <div a={3} b={4} />;\n");

    git_ok(&["branch", "other"])?;
    write("const view = <div a={5} b={4} />;\n")?;
    git_ok(&["commit", "-qam", "conflict ours"])?;
    git_ok(&["switch", "-q", "other"])?;
    write("const view = <div a={6} b={4} />;\n")?;
    git_ok(&["commit", "-qam", "conflict theirs"])?;
    git_ok(&["switch", "-q", "main"])?;
    status(&git(&["merge", "--no-edit", "other"])?, 1);
    let conflict = case.read(filename)?;
    assert!(conflict.contains("<<<<<<< ours\nconst view = <div a={5} b={4} />;\n"));
    assert!(conflict.contains("=======\nconst view = <div a={6} b={4} />;\n>>>>>>> theirs\n"));
    Ok(())
}

#[test]
fn test_formatter_vs_logic() -> TestResult {
    let base = "const title = 'subtotal';\nfunction total(price: number, fee: number) {\n  return price - fee;\n}\nreport(title, total(10, 2));\n";
    let left = "const title = \"subtotal\"\nfunction total(\n  price: number,\n  fee: number,\n) {\n  return price - fee\n}\nreport(\n  title,\n  total(10, 2),\n)\n";
    let right = base.replace("price - fee", "price + fee");
    let base_cst = semantic_merge::arena::CstArena::parse(base.as_bytes(), Dialect::TypeScript)?;
    let left_cst = semantic_merge::arena::CstArena::parse(left.as_bytes(), Dialect::TypeScript)?;
    let root = semantic_merge::arena::ROOT;
    assert_ne!(
        base_cst.node(root).merkle_hash,
        left_cst.node(root).merkle_hash
    );
    assert_eq!(
        base_cst.node(root).semantic_hash,
        left_cst.node(root).semantic_hash
    );
    let matches = semantic_merge::matcher::match_trees(&base_cst, &left_cst);
    assert_eq!(
        matches.other(base_cst.node(root).children[1]),
        Some(left_cst.node(root).children[1])
    );

    let case = Case::new(base, left, &right)?;
    let output = case.merge(&["--json-conflicts"])?;
    status(&output, 0);
    assert_eq!(serde_json::from_slice::<Value>(&output.stdout)?, json!([]));
    assert!(case.read("ours")?.contains("return price + fee"));
    Ok(())
}

#[test]
fn test_wrapper_plus_inner_edit() -> TestResult {
    let base = "function process() {\n  prepare();\n  load();\n  authorize(1);\n  apply();\n  finish();\n}\n";
    let left = "function process() {\n  try {\n    prepare();\n    load();\n    authorize(1);\n    apply();\n    finish();\n  } catch (e) { log(e); }\n}\n";
    let right = base.replace("authorize(1)", "authorize(2)");
    let case = Case::new(base, left, &right)?;
    let output = case.merge(&["--json-conflicts"])?;
    status(&output, 0);
    assert_eq!(serde_json::from_slice::<Value>(&output.stdout)?, json!([]));
    assert_eq!(
        case.read("ours")?,
        left.replace("authorize(1)", "authorize(2)")
    );
    Ok(())
}

#[test]
fn wrapper_reindents_multiline_edits_without_changing_template_text() -> TestResult {
    let base = "function work() {\n  before();\n  publish('old');\n  after();\n}\n";
    let left =
        "function work() {\n  before();\n  if (ready) {\n    publish('old');\n  }\n  after();\n}\n";
    let right = base.replace(
        "publish('old');",
        "publish(\n    'new',\n    TEMPLATE\n  );",
    );
    let right = right.replace("TEMPLATE", concat!("\x60first\n", "  literal\x60"));
    let expected = left.replace(
        "publish('old');",
        concat!(
            "publish(\n      'new',\n      \x60first\n",
            "  literal\x60\n    );"
        ),
    );
    let result = merge(
        base.as_bytes(),
        left.as_bytes(),
        right.as_bytes(),
        Dialect::TypeScript,
    )?;
    assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
    assert_eq!(result.output, expected.as_bytes());
    Ok(())
}

#[test]
fn test_move_plus_param_and_body_refactor() -> TestResult {
    let base = "function calculateTotal(items: number[]) {\n  let total = 0;\n  for (const item of items) {\n    total += item;\n  }\n  return total;\n}\n\nconst invoiceId = 42;\n";
    let left = "const invoiceId = 42;\n\nfunction calculateTotal(items: number[], taxRate: number) {\n  let total = 0;\n  for (const item of items) {\n    total += item;\n  }\n  return total;\n}\n";
    let right = "function calculateTotal(items: number[]) {\n  return items.reduce((total, item) => total + item, 0);\n}\n\nconst invoiceId = 42;\n";
    let case = Case::new(base, left, right)?;
    let output = case.merge(&["--json-conflicts"])?;
    status(&output, 0);
    assert_eq!(serde_json::from_slice::<Value>(&output.stdout)?, json!([]));
    assert_eq!(
        case.read("ours")?,
        "const invoiceId = 42;\n\nfunction calculateTotal(items: number[], taxRate: number) {\n  return items.reduce((total, item) => total + item, 0);\n}\n"
    );
    Ok(())
}

#[test]
fn moved_method_merges_an_optional_return_type_and_an_edited_body() -> TestResult {
    let base = b"class Bill {\n  total(items: number[]) { return sum(items); }\n  label() { return 'bill'; }\n}\n";
    let left = b"class Bill {\n  label() { return 'bill'; }\n  total(items: number[], taxRate: number): number { return sum(items); }\n}\n";
    let right = b"class Bill {\n  total(items: number[]) { return items.reduce((a, b) => a + b, 0); }\n  label() { return 'bill'; }\n}\n";
    let expected = b"class Bill {\n  label() { return 'bill'; }\n  total(items: number[], taxRate: number): number { return items.reduce((a, b) => a + b, 0); }\n}\n";
    let result = merge(base, left, right, Dialect::TypeScript)?;
    assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
    assert_eq!(result.output, expected);
    Ok(())
}

#[test]
fn wrapper_keeps_inner_edits_in_for_and_while_bodies() -> TestResult {
    let base = b"function run() {\n  setup();\n  tick(1);\n  finish();\n}\n";
    let right = b"function run() {\n  setup();\n  tick(2);\n  finish();\n}\n";
    for header in ["for (let i = 0; i < 3; i++)", "while (ready)"] {
        let left = format!(
            "function run() {{\n  setup();\n  {header} {{\n    tick(1);\n  }}\n  finish();\n}}\n"
        );
        let result = merge(base, left.as_bytes(), right, Dialect::TypeScript)?;
        assert!(
            result.conflicts.is_empty(),
            "{header}: {:?}",
            result.conflicts
        );
        assert_eq!(result.output, left.replace("tick(1)", "tick(2)").as_bytes());
    }
    Ok(())
}

#[test]
fn existing_block_can_become_the_wrapper_body() -> TestResult {
    let base = b"{\n  first();\n  work(1);\n  last();\n}\n";
    let left = b"try {\n    first();\n    work(1);\n    last();\n} catch (error) { log(error); }\n";
    let right = b"{\n  first();\n  work(2);\n  last();\n}\n";
    let result = merge(base, left, right, Dialect::TypeScript)?;
    assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
    assert_eq!(
        result.output,
        b"try {\n    first();\n    work(2);\n    last();\n} catch (error) { log(error); }\n"
    );
    Ok(())
}

#[test]
fn edits_to_a_call_target_and_the_other_branchs_arguments_require_review() -> TestResult {
    let base = b"function render() { chunks.push('<h5>'); }\n";
    let target_changed = b"function render() { output.push('<h5>'); }\n";
    let arguments_changed = b"function render() { chunks.push('<h3>'); }\n";
    for (left, right) in [
        (target_changed.as_slice(), arguments_changed.as_slice()),
        (arguments_changed.as_slice(), target_changed.as_slice()),
    ] {
        let result = merge(base, left, right, Dialect::TypeScript)?;
        assert_eq!(result.conflicts.len(), 1, "{:?}", result.conflicts);
        let report = serde_json::to_value(&result.conflicts[0])?;
        assert_eq!(report["kind"], "call_expression");
        assert_eq!(report["reason"], "call_target_and_arguments");
    }
    Ok(())
}
