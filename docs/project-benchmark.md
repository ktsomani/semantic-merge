# Project-level comparison on 30 real pull requests

We replayed 45 supported TypeScript files across 30 PRs with passing
recorded controls. The cohort includes 30 genuinely
jointly edited PRs and 0 one-sided controls. It spans
13 Hono test runs, 10 TypeScript Website
documentation generator runs, and 7 Website
localization bundle checks.

| Tool | Matched reference check | Passed with different artifacts or tests | Failed project check | Flagged PRs | Tool error |
| --- | ---: | ---: | ---: | ---: | ---: |
| Git | 18 | 0 | 0 | 12 | 0 |
| Semantic Merge | 14 | 0 | 0 | 16 | 0 |
| Weave | 21 | 1 | 0 | 8 | 0 |
| Mergiraf | 22 | 1 | 0 | 7 | 0 |

## Reviewed differences

- Mergiraf returned clean for the documentation generator and its build exited
  successfully. The emitted English page lost the indentation class and used
  h3 headings where the maintainer output used h4. Its artifact had exactly
  the same SHA-256 as the earlier faulty Semantic Merge result on this PR.
  Patched Semantic Merge, Git and Weave flagged the file. [TypeScript Website PR #1785](https://github.com/microsoft/TypeScript-Website/pull/1785)
- Weave emitted the same translation keys and values, with a different
  property enumeration order. The checked-in application consumer looks up
  translations by key. Browser rendering remains outside this check.
  [TypeScript Website PR #807](https://github.com/microsoft/TypeScript-Website/pull/807)

## Reproduce

The Windows kit contains the exact benchmark executable, dependency
lockfiles, setup script, runner, manifest, and original results.
The release also includes the raw per-PR results and HTML diff.

[Download the benchmark kit](https://github.com/ktsomani/semantic-merge/releases/tag/project-benchmark-v1) · [Read the HTML diff](project-benchmark-html.diff)

## Method

The manifest pins the real merge or branch-sync commit and its two parents.
Each tool received identical Base, Ours and Theirs blobs for all qualifying
paths within the chosen project check. Its clean outputs were overlaid into a
fresh archive of the recorded tree. All other paths used the recorded content.
A file conflict makes the PR require review. Tool errors are shown separately.

Hono runs selected existing Vitest tests covering affected modules on Node 22.
The recorded Hono controls exercised 1415 test executions.
Legacy Jest-compatible tests use a small runner adapter where required.
The Website runs the actual TSConfig generators with the historical TypeScript
version. The localization check bundles and executes real translation modules
and compares the emitted data. Byte-identical overlays share a project check
because their full project inputs are identical.

For tests, matching means the same test names and outcomes. For generated
artifacts, matching means equal output bytes. A difference merits inspection
and can include formatting or test inventory changes. The findings apply to
the configured tests, generators, and bundle checks.

## Per-PR outcomes

| PR | Check | Files | Git | Semantic Merge | Weave | Mergiraf |
| --- | --- | ---: | --- | --- | --- | --- |
| [honojs/hono #3144](https://github.com/honojs/hono/pull/3144) | hono | 1 | matches | matches | matches | matches |
| [microsoft/TypeScript-Website #2473](https://github.com/microsoft/TypeScript-Website/pull/2473) | tsconfig | 1 | matches | matches | matches | matches |
| [honojs/hono #2769](https://github.com/honojs/hono/pull/2769) | hono | 1 | conflict | conflict | conflict | conflict |
| [honojs/hono #2454](https://github.com/honojs/hono/pull/2454) | hono | 2 | matches | matches | matches | matches |
| [microsoft/TypeScript-Website #2059](https://github.com/microsoft/TypeScript-Website/pull/2059) | tsconfig | 1 | conflict | conflict | conflict | conflict |
| [honojs/hono #2327](https://github.com/honojs/hono/pull/2327) | hono | 4 | conflict | conflict | conflict | conflict |
| [microsoft/TypeScript-Website #1785](https://github.com/microsoft/TypeScript-Website/pull/1785) | tsconfig | 2 | conflict | conflict | conflict | different artifacts |
| [honojs/hono #2167](https://github.com/honojs/hono/pull/2167) | hono | 2 | matches | conflict | matches | matches |
| [honojs/hono #1895](https://github.com/honojs/hono/pull/1895) | hono | 3 | matches | matches | matches | matches |
| [honojs/hono #1774](https://github.com/honojs/hono/pull/1774) | hono | 2 | matches | conflict | matches | matches |
| [honojs/hono #1589](https://github.com/honojs/hono/pull/1589) | hono | 1 | matches | conflict | matches | matches |
| [honojs/hono #1489](https://github.com/honojs/hono/pull/1489) | hono | 1 | matches | matches | matches | matches |
| [honojs/hono #1690](https://github.com/honojs/hono/pull/1690) | hono | 2 | matches | conflict | matches | matches |
| [microsoft/TypeScript-Website #2894](https://github.com/microsoft/TypeScript-Website/pull/2894) | tsconfig | 1 | matches | matches | matches | matches |
| [microsoft/TypeScript-Website #2897](https://github.com/microsoft/TypeScript-Website/pull/2897) | tsconfig | 1 | matches | conflict | matches | matches |
| [microsoft/TypeScript-Website #2103](https://github.com/microsoft/TypeScript-Website/pull/2103) | tsconfig | 1 | matches | matches | matches | matches |
| [microsoft/TypeScript-Website #1768](https://github.com/microsoft/TypeScript-Website/pull/1768) | tsconfig | 1 | matches | matches | matches | matches |
| [honojs/hono #905](https://github.com/honojs/hono/pull/905) | hono | 2 | conflict | conflict | conflict | conflict |
| [honojs/hono #221](https://github.com/honojs/hono/pull/221) | hono | 1 | matches | matches | conflict | matches |
| [honojs/hono #95](https://github.com/honojs/hono/pull/95) | hono | 5 | conflict | conflict | conflict | conflict |
| [microsoft/TypeScript-Website #971](https://github.com/microsoft/TypeScript-Website/pull/971) | tsconfig | 1 | matches | conflict | matches | matches |
| [microsoft/TypeScript-Website #919](https://github.com/microsoft/TypeScript-Website/pull/919) | localization | 1 | matches | matches | matches | matches |
| [microsoft/TypeScript-Website #833](https://github.com/microsoft/TypeScript-Website/pull/833) | localization | 1 | matches | matches | matches | matches |
| [microsoft/TypeScript-Website #806](https://github.com/microsoft/TypeScript-Website/pull/806) | localization | 1 | conflict | conflict | matches | matches |
| [microsoft/TypeScript-Website #807](https://github.com/microsoft/TypeScript-Website/pull/807) | localization | 1 | conflict | conflict | different artifacts | matches |
| [microsoft/TypeScript-Website #809](https://github.com/microsoft/TypeScript-Website/pull/809) | localization | 1 | conflict | conflict | matches | matches |
| [microsoft/TypeScript-Website #587](https://github.com/microsoft/TypeScript-Website/pull/587) | localization | 1 | conflict | matches | matches | matches |
| [microsoft/TypeScript-Website #781](https://github.com/microsoft/TypeScript-Website/pull/781) | tsconfig | 1 | matches | matches | matches | matches |
| [microsoft/TypeScript-Website #527](https://github.com/microsoft/TypeScript-Website/pull/527) | tsconfig | 1 | conflict | matches | matches | conflict |
| [microsoft/TypeScript-Website #297](https://github.com/microsoft/TypeScript-Website/pull/297) | localization | 1 | conflict | conflict | conflict | conflict |

## Tool versions

- git version 2.55.0.windows.4
- semantic-merge 0.1.1
- weave-driver 0.7.1
- mergiraf 0.20.0

Semantic Merge executable SHA-256 2844baf72b627b72ae9312be23a040e369f36ba9a6f718e91e70599339adc7fd
