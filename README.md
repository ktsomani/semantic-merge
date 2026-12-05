# Semantic Merge

**The build passed. The generated HTML was wrong.** In a replay of 30 real pull
requests, Semantic Merge marked one merge clean even though the TypeScript
Website documentation generator produced different HTML from the maintainers’
resolution.

Semantic Merge is a Rust Git merge driver. **It only merges TypeScript (`.ts`)
and TSX (`.tsx`) today.** It uses Tree-sitter to match moved declarations and
combine independent edits.

## Results

The **30-PR project benchmark** compared Git, Semantic Merge, Weave, and
Mergiraf on the same TypeScript inputs. One driver returned clean and its
build passed, but the generated HTML changed. Semantic Merge matched all 14
project checks it accepted and flagged 16 PRs for review. Weave matched 21
and flagged 8.

[Project benchmark and reproduction](docs/project-benchmark.md)

The v0.1.1 release replayed **300 real PRs and 314 TypeScript or
TSX files**. It merged **290 files cleanly**, with 288 matching the recorded
merge byte for byte and two differing only in formatting. We observed **zero
silent regressions** in the file-level replay. The driver flagged **24 files**
for review and Git flagged **17**. The patch resolved all 12 one-sided false
conflicts from v0.1.0 on this sample. The replay checks file outputs against recorded
merges and does not run the projects’ builds or tests.

[300-PR replay report](docs/real-pr-replay-300.md)

Across **30 real PRs and 56 files**, the first run found one silent behavioral
regression. After patching the driver to flag the conflicting call edits, we
replayed the same 30 PRs and observed **0 silent behavioral regressions** among
clean results. The patched driver flagged **21 files** for review. Git flagged
**9** on the same sample.

[30-PR replay report](docs/real-pr-replay.md) · [TypeScript Website PR #1785](https://github.com/microsoft/TypeScript-Website/pull/1785)

## Install and configure

Run the following from this directory with a Rust toolchain and a C compiler
available. The Tree-sitter grammars build from C source.
A [Windows x64 build](https://github.com/ktsomani/semantic-merge/releases/tag/v0.1.1)
is available on GitHub Releases.

~~~sh
cargo test --locked
cargo install --path . --locked
semantic-merge init
~~~

Apply the two snippets printed by `init` in the repository where the driver
will run. Add the patterns to `.gitattributes` and add the driver configuration
to the repository's Git config. The configuration can also be set from that
repository with these POSIX shell or PowerShell commands.

~~~sh
git config --local merge.semantic-merge.name 'TypeScript CST three-way merge'
git config --local merge.semantic-merge.driver 'semantic-merge merge %O %A %B --path=%P'
~~~

Commit `.gitattributes` so other clones receive the file associations. Each
clone needs its own driver configuration and the executable on `PATH`.
Git's `%P` argument supplies the original path so the driver can select the TSX
grammar even when Git's temporary files have no extension.
[Git custom merge drivers](https://git-scm.com/docs/gitattributes#_defining_a_custom_merge_driver)

## CLI and JSON reports

~~~sh
semantic-merge merge base.ts ours.ts theirs.ts --output merged.ts --json-conflicts
~~~

The command writes to `ours.ts` by default. `--path` provides the original
file path and `--dialect ts|tsx` overrides grammar selection. `--json-conflicts`
writes a JSON array to stdout, including `[]` for a clean merge. Merged source
and Git conflict markers go to the output file.

| Exit status | Meaning |
| --- | --- |
| `0` | Clean merge |
| `1` | Conflicts recorded in the merged file |
| `129` | Invalid invocation or operational failure such as an unreadable input or unwritable output |

Each conflict has a CST `kind`, optional `symbol`, `reason`, and snippets and
ranges for `base`, `left`, and `right`. An absent side has a `null` snippet and
range. Byte ranges are zero-based and end-exclusive. Line ranges are one-based
and inclusive.

## Merge behavior

- Untouched syntax and its internal trivia are copied from the original source
  buffers. Where independently edited lists create a new adjacency, the driver
  supplies the necessary separator.
- Independent additions keep the order each branch establishes. The driver
  uses stable keys to order additions whose relative position is unspecified.
- Side-effect-only imports, object spreads, computed or effectful object
  members, and interface overloads can require manual resolution when both
  sides modify their ordering. The driver flags duplicate local import names,
  lexical binding collisions, and newly overlapping identifier and string
  object keys with equivalent spellings such as `x` and `"\u0078"`.
- A declaration reordered among its siblings can receive edits made on the
  other side. Moves across lexical scopes can require manual resolution.
- The engine checks syntax in clean candidates and validates synthesized
  statement boundaries that could be affected by automatic semicolon insertion.
  When it copies one side byte for byte, it can carry forward parser errors
  at unchanged sites in the base. Newly reported parser errors still conflict.
- Inputs have an 8 MiB limit each. Structural merging also has a 500,000-node
  limit per input and reports a conflict when CST height reaches 256. The CLI
  stages, syncs, and atomically replaces regular output files.

## Release verification

~~~sh
cargo fmt --check
cargo test --locked
cargo test --locked real_git_invokes_the_driver_for_tsx_and_reports_conflicts -- --ignored
cargo build --release --locked
~~~

The Git test uses a temporary repository and exercises both clean and
conflicted merges for a TSX path with spaces and a leading hyphen. It requires
Git and permission to launch the configured merge driver.

Before enabling the driver repo-wide, replay representative concurrent changes
from that repository and run its TypeScript checker and test suite on clean
merges. Distinct value-import additions still share an assumed ordering policy
when neither branch establishes their relative order. Repositories with
cross-module initialization dependencies should include those cases in rollout
verification.
