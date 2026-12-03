# 300-PR replay

The v0.1.1 Windows build replayed **314 TypeScript and TSX files from 300
public PRs**. Of the **290 clean merges**, 288 matched the recorded file byte
for byte and two differed only in formatting. Every clean file parsed with
TypeScript 5.9.3. We observed **zero silent regressions**
in the file-level comparison.

| Cohort | PRs | Files | Driver exact | Driver formatting-only | Driver conflicts | Git exact | Git conflicts |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Both branches edited the file | 43 | 57 | 31 | 2 | 24 | 40 | 17 |
| One-sided controls | 257 | 257 | 257 | 0 | 0 | 257 | 0 |
| **All** | **300** | **314** | **288** | **2** | **24** | **297** | **17** |

On the same sample, v0.1.0 reported 12 false conflicts on one-sided edits to
files that the independent TypeScript parser accepted. v0.1.1 reproduced the
recorded file byte for byte in all 12 cases. Outputs for jointly edited files
were identical between driver versions.

## Method

We froze the sample before running v0.1.0 and excluded the original 30 PRs.
The replay uses real merge-base and branch blobs for same-path TS/TSX changes
from Hono, Monaco Editor, TypeScript Website, and vscode-eslint. The joint
cohort includes both final PR merges and branch-sync commits reachable from
PR heads. One-sided controls contribute one file per PR.

We compared both drivers against the recorded merge and checked every clean
output with the TypeScript parser. The two byte differences had the same syntax
and tokens as the recorded results. [TypeScript Website PR #587](https://github.com/microsoft/TypeScript-Website/pull/587) · [PR #260](https://github.com/microsoft/TypeScript-Website/pull/260)

This replay measures file-level agreement and parsing. Project type checks,
tests, and generated artifacts were outside its scope.

Executable SHA-256 d2de28ec03efa0e7b40ea79d893639865527608562361055897f378df9f04d86
Frozen manifest SHA-256 40a8bda08340a99fb8b9d9488acd9a2182df0e321b96a93bcf917c24795ac3d5
Baseline Git git version 2.55.0.windows.4

[Per-file audit](https://github.com/ktsomani/semantic-merge/releases/download/v0.1.1/semantic-merge-v0.1.1-300-pr-audit.json) · [Pinned sample manifest](https://github.com/ktsomani/semantic-merge/releases/download/v0.1.1/300-pr-manifest.json)
