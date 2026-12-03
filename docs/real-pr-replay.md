# Semantic Merge real-PR replay

30 public pull requests across three repositories · 30 November 2026

**The initial build returned success for one output with a behavioral difference.** A regression fix now reports that case as a conflict. The patched build replayed the same 30 PRs.

The exact-match gate still flagged one clean output after the fix. Manual review and an independent TypeScript syntax-tree comparison confirmed the difference was limited to formatting. The rerun exposed zero behavioral differences among the clean results in this sample.

## File results

| Outcome | Initial driver | Patched driver | Git merge-file |
| --- | ---: | ---: | ---: |
| Exact match to recorded resolution | 34 | 34 | 47 |
| Clean formatting-only difference, reviewed | 1 | 1 | 0 |
| Clean behavioral difference, observed | 1 | 0 | 0 |
| Explicit conflict | 20 | 21 | 9 |
| Files replayed | 56 | 56 | 56 |

All 9 files that Git flagged also required review with the patched driver. Git returned 47 exact results. The patched driver returned 34 exact results and one independently verified formatting variant.

## Reviewed differences

- **TypeScript Website #1785.** One branch renamed a receiver in the documentation generator while the other changed call arguments. The initial result changed an HTML indentation class and heading level relative to the recorded resolution. The patched driver returns an explicit conflict for competing call target and argument edits. [Pull request](https://github.com/microsoft/TypeScript-Website/pull/1785)
- **TypeScript Website #2473.** The clean output differs in line wrapping and the quote delimiter of an unchanged replacement string. Both versions parsed and produced the same independent AST and token fingerprint. [Pull request](https://github.com/microsoft/TypeScript-Website/pull/2473)

## Sample and verification

- The sample contains 11 Hono PRs, 13 TypeScript Website PRs, and 6 VS Code ESLint PRs.
- 16 cases use a two-parent branch-sync commit in the PR. The other 14 use the final PR merge commit.
- Each case uses its unique merge base, the two parent blobs, and the recorded integration blob. The replay covers TypeScript or TSX files edited at the same path on both branches. 7 candidates with identical branch inputs were skipped.
- Every clean output was parsed with the TypeScript 5.5.4 compiler API. The file-level line merge baseline was git merge-file -p using git version 2.55.0.windows.4.
- The patched build was tested on the sample that exposed the issue. Evidence covers file contents and syntax in the selected replays. A fresh holdout and project-level type checks and tests are needed for broader claims.

## Per-PR evidence

| Pull request | Replayed commit | Files | Exact | Formatting only | Driver conflicts | Git conflicts |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| [honojs/hono#3144](https://github.com/honojs/hono/pull/3144) | [Branch sync 9987b590](https://github.com/honojs/hono/commit/9987b5908f708cde7b3e93ccceac28f122faaea6) | 1 | 1 | 0 | 0 | 0 |
| [microsoft/TypeScript-Website#2473](https://github.com/microsoft/TypeScript-Website/pull/2473) | [Branch sync eebe058c](https://github.com/microsoft/TypeScript-Website/commit/eebe058cd196c98179277cf66a791a8fceaf372a) | 2 | 0 | 1 | 1 | 1 |
| [honojs/hono#2769](https://github.com/honojs/hono/pull/2769) | [Branch sync 836a8a88](https://github.com/honojs/hono/commit/836a8a882d29892457981506988acfc4ca579017) | 1 | 0 | 0 | 1 | 1 |
| [microsoft/TypeScript-Website#1997](https://github.com/microsoft/TypeScript-Website/pull/1997) | [Branch sync b5790ee0](https://github.com/microsoft/TypeScript-Website/commit/b5790ee02cc46313d65cfb4fc52b13570717db7f) | 2 | 0 | 0 | 2 | 1 |
| [honojs/hono#2454](https://github.com/honojs/hono/pull/2454) | [Branch sync a85b6702](https://github.com/honojs/hono/commit/a85b670202ac065d850a3766c9289ce9aa40fbad) | 3 | 3 | 0 | 0 | 0 |
| [microsoft/TypeScript-Website#2059](https://github.com/microsoft/TypeScript-Website/pull/2059) | [Branch sync a51bd32b](https://github.com/microsoft/TypeScript-Website/commit/a51bd32bcbbf1f4a44b8b1fe6d6307729c1f4313) | 1 | 0 | 0 | 1 | 1 |
| [honojs/hono#2327](https://github.com/honojs/hono/pull/2327) | [Branch sync a64be6d8](https://github.com/honojs/hono/commit/a64be6d828c07e337ccb306611ca622812dc3aeb) | 6 | 3 | 0 | 3 | 3 |
| [microsoft/TypeScript-Website#1785](https://github.com/microsoft/TypeScript-Website/pull/1785) | [Branch sync beb190f4](https://github.com/microsoft/TypeScript-Website/commit/beb190f4479a272707e8fc0a45f9f0f7f51a83ac) | 2 | 1 | 0 | 1 | 1 |
| [honojs/hono#2167](https://github.com/honojs/hono/pull/2167) | [Branch sync 651c4977](https://github.com/honojs/hono/commit/651c4977fdcb0e9a64480a847f1217337e4616e4) | 3 | 1 | 0 | 2 | 0 |
| [microsoft/TypeScript-Website#1619](https://github.com/microsoft/TypeScript-Website/pull/1619) | [Branch sync bf1355c6](https://github.com/microsoft/TypeScript-Website/commit/bf1355c6139cfd942cbf3e9a08452e42688bf101) | 1 | 1 | 0 | 0 | 0 |
| [honojs/hono#1895](https://github.com/honojs/hono/pull/1895) | [Branch sync 0e7f5199](https://github.com/honojs/hono/commit/0e7f519916078fa9dfa164656882957335808fe6) | 5 | 5 | 0 | 0 | 0 |
| [honojs/hono#1774](https://github.com/honojs/hono/pull/1774) | [Branch sync 472fee36](https://github.com/honojs/hono/commit/472fee3629a6bcac467bc78f858f7935cbe985f4) | 3 | 1 | 0 | 2 | 0 |
| [microsoft/TypeScript-Website#1541](https://github.com/microsoft/TypeScript-Website/pull/1541) | [Branch sync 3a2fda08](https://github.com/microsoft/TypeScript-Website/commit/3a2fda08addff63adf1a1c0dea9155141d03df46) | 1 | 0 | 0 | 1 | 1 |
| [honojs/hono#1589](https://github.com/honojs/hono/pull/1589) | [Branch sync 71888275](https://github.com/honojs/hono/commit/718882753773ad883553c1a0713dea8fea39a3ef) | 2 | 0 | 0 | 2 | 0 |
| [honojs/hono#1489](https://github.com/honojs/hono/pull/1489) | [Branch sync 6c374623](https://github.com/honojs/hono/commit/6c374623edb0434290ff5b464e763b7d51a244c6) | 1 | 1 | 0 | 0 | 0 |
| [honojs/hono#1436](https://github.com/honojs/hono/pull/1436) | [Branch sync f2bdfd84](https://github.com/honojs/hono/commit/f2bdfd84234f9571dbdcc24dc1fefb3eb6a91a55) | 4 | 2 | 0 | 2 | 0 |
| [honojs/hono#1690](https://github.com/honojs/hono/pull/1690) | [Final merge 5e3e85a1](https://github.com/honojs/hono/commit/5e3e85a179b480e90865665d7505483d5a27521c) | 4 | 2 | 0 | 2 | 0 |
| [microsoft/TypeScript-Website#2894](https://github.com/microsoft/TypeScript-Website/pull/2894) | [Final merge 6ef44ab6](https://github.com/microsoft/TypeScript-Website/commit/6ef44ab6f6723b3ae9a50b12d434799ce4b42136) | 1 | 1 | 0 | 0 | 0 |
| [microsoft/vscode-eslint#555](https://github.com/microsoft/vscode-eslint/pull/555) | [Final merge e6b6c1e1](https://github.com/microsoft/vscode-eslint/commit/e6b6c1e14814294f8995c6abc66e5f5474d0e7bb) | 1 | 1 | 0 | 0 | 0 |
| [microsoft/TypeScript-Website#2897](https://github.com/microsoft/TypeScript-Website/pull/2897) | [Final merge 7601ecad](https://github.com/microsoft/TypeScript-Website/commit/7601ecad1e324f9f513445ecb36c400bdb6e5505) | 1 | 0 | 0 | 1 | 0 |
| [microsoft/vscode-eslint#410](https://github.com/microsoft/vscode-eslint/pull/410) | [Final merge 09418a44](https://github.com/microsoft/vscode-eslint/commit/09418a44bfb482f5a357e215bdec4a1fa64905f3) | 1 | 1 | 0 | 0 | 0 |
| [microsoft/TypeScript-Website#2134](https://github.com/microsoft/TypeScript-Website/pull/2134) | [Final merge 8dc77be1](https://github.com/microsoft/TypeScript-Website/commit/8dc77be1d37d39eb0e1543e47b4d9004fc5b045f) | 2 | 2 | 0 | 0 | 0 |
| [microsoft/vscode-eslint#146](https://github.com/microsoft/vscode-eslint/pull/146) | [Final merge 89ed341d](https://github.com/microsoft/vscode-eslint/commit/89ed341d1355514c67f0ceb844117f26eb07a83d) | 1 | 1 | 0 | 0 | 0 |
| [microsoft/TypeScript-Website#2103](https://github.com/microsoft/TypeScript-Website/pull/2103) | [Final merge de463579](https://github.com/microsoft/TypeScript-Website/commit/de46357984b173f2bd64028b803f161cb78267e8) | 1 | 1 | 0 | 0 | 0 |
| [microsoft/vscode-eslint#153](https://github.com/microsoft/vscode-eslint/pull/153) | [Final merge 3b373ebf](https://github.com/microsoft/vscode-eslint/commit/3b373ebf246bd4b737639578f57225c209fbf28f) | 1 | 1 | 0 | 0 | 0 |
| [microsoft/TypeScript-Website#2034](https://github.com/microsoft/TypeScript-Website/pull/2034) | [Final merge 8163e666](https://github.com/microsoft/TypeScript-Website/commit/8163e666084e957b5a10e0e51905c57f83f6c029) | 1 | 1 | 0 | 0 | 0 |
| [microsoft/vscode-eslint#102](https://github.com/microsoft/vscode-eslint/pull/102) | [Final merge a030b5a7](https://github.com/microsoft/vscode-eslint/commit/a030b5a7caa916150a7575bbfb84211c15c0036e) | 1 | 1 | 0 | 0 | 0 |
| [microsoft/TypeScript-Website#1768](https://github.com/microsoft/TypeScript-Website/pull/1768) | [Final merge fb0e949a](https://github.com/microsoft/TypeScript-Website/commit/fb0e949a1b5d5b10290855a5c4e41b43afde0a61) | 1 | 1 | 0 | 0 | 0 |
| [microsoft/vscode-eslint#8](https://github.com/microsoft/vscode-eslint/pull/8) | [Final merge 1b49d8b5](https://github.com/microsoft/vscode-eslint/commit/1b49d8b5c0cf7bc723d8f2b1d9b104d23dd8e574) | 1 | 1 | 0 | 0 | 0 |
| [microsoft/TypeScript-Website#1647](https://github.com/microsoft/TypeScript-Website/pull/1647) | [Final merge f259500b](https://github.com/microsoft/TypeScript-Website/commit/f259500b828e7c67b87dff309e2962a9719dd89b) | 1 | 1 | 0 | 0 | 0 |

The JSON audit records the exact commits, per-file outcomes, SHA-256 hashes, and both builds’ results.
