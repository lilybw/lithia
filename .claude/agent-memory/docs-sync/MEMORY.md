<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# docs-sync memory

- Branches (2026-12-03): work starts from `origin/research-and-development` and is compared with it;
  pull requests go into it, and only `research-and-development` goes to `nightly`, when the maintainer
  asks.

- The README's example is a doctest (`ReadmeExample` in crates/lithia/src/lib.rs) since it went stale
  once, still importing `effect` after the rename to `node!`.
- Spec layout: §3 declares the API (check against `outline.py show crates/lithia/src --pub`), §13 lists
  the validation cases, §16 the roadmap (changes that keep API and behaviour, then the two that would
  not), §17 open questions (before 1.0, then additive).
- CHANGELOG rows: `| section | change | found by |`, appended to the open version's table; old rows keep
  old names such as `effect!`.
- `spec_pdf.py` changes the PDF's bytes on every print: reprint only when the text changed.
- The maintainers' progress notes live in a claude.ai project, not in the repository.
- The spec has no changes table of its own: its line 3 date and `CHANGELOG.md` are all there is.
- The workspace version lives in the root `Cargo.toml` (three places, with `lithia-macro`'s `=` pin);
  `cargo update -w --offline` rewrites `Cargo.lock`. Mentions of `1.0.0-rc.1` in `publish.yml`,
  `release.py` and CONTRIBUTING are examples of the form, not the current version.
- The scheduling research's proposed spec text and conclusions are in
  `lithia-research/research/scheduling/*/README.md` and `ADOPTION.md`; the numbers in §15 and
  `docs/BENCHMARKS.md` were brought up to rc.2 on 2026-12-01 (A/B in `/home/claude/bench-results-rc2final`).
- The benchmark A/B method: detached worktrees of `origin/nightly` and the rc.2 commit in the scratchpad,
  `cargo bench -p lithia-bench --no-run` each, six runs alternating, `--bench allocs` once each, under
  `cpu.lock`. Rows print `| name | result | informs |`, the number before its label; a parser
  (`summarize.py` beside that A/B's output) gives medians. "Within noise" is overlapping ranges or under 5%.
  Mesh run counts depend on scheduling (n=8 gave 15 to 25 across runs): never read as a change.
- §15's "about 4 µs as a task of its own" is the v0.4.0 figure; no bench measures it any more.
- Counts to re-check each release: loom models (`grep -rc '#\[test\]' crates/test/tests/loom`, 65), kept
  mutations (ids in `mutations.py`, W1-W21 and the others), TLA+ models (counts.tsv rows without `/`, 53).
  `docs/VERIFICATION.md` states the loom count and the mutation ids; no doc states the workspace test count.
- Doc comments in test files are checked by hand for the two-line rule: a block of `///` or `//!` lines
  longer than two; rationale goes in a plain `//` comment under it.
- A spec fix to a regression that never shipped in a release (a comparator under the cell lock, wave
  pruning) needs no CHANGELOG row: the rows are against the last release.
- A wording pass over a release: the code's doc and `//` comments and the `.tla` comments were already in
  the house voice at rc.2 (no `///` block over two lines; `/tmp/.../blocks.py`-style check: group `///`
  lines, test against the diff's added line numbers). The slop was in the spec's long single-line
  paragraphs, the CHANGELOG rows and `docs/tla/README.md` ("now", semicolon chains). Check those first.
- `spec_pdf.py` waits on the shared CPU lock behind TLC runs of other sessions and can take 20 minutes.
