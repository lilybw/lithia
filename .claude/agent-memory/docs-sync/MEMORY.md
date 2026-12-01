<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# docs-sync memory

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
  `docs/BENCHMARKS.md` (3.2 allocations per chain run is the recorded figure; §15's 10 is older) wait
  for a measured build.
