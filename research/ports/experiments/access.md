<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# PH7 `access`: lithion's access module, named for its surface's hash

Branch `research/ports/access` (tip `0850b22`, engine `682095d`), stacked on [`reserved`](reserved.md)
(`d86acda`) from BASE `fe01e12`; `0850b22` is `reserved`'s TLA+ gate.

**Hypothesis.** The maintainer's decision (2026-12-01, options B and C in `ADOPTION.md`): each crate on
lithia gets an access module of its own, `__lithion_access_<hash>`, the hash of its surface's outline, so
a crate naming it breaks loudly when the surface changes; a `lithion-access` feature compiles it; ports
are types, not `u64`s. *Disproved if* a change to a signature, doc comment or constant of the surface
keeps the name, a change outside it renames it, or plain nodes move beyond ±0.5% of the parent.

## Change

- `crates/lithia/src/access/ports.rs`: `Port` (`Port::STATUS`, `Port::FAILURE`, `Port::VALUES`) and
  `PortSet`, which the engine uses in place of `PortMask = u64`. `access/lithion.rs`: `ports`, `reads`,
  `Diff<K>` spelled out as functions and aliases, not re-exports, so the outline is the contract, and
  `Options` re-exported; its doc comment describes `node!`'s `__layer`. Lint attributes in `access/mod.rs`.
- `access/generated.rs`, written by `.github/scripts/access.py` (`--check`, `--hash`): the hashed module
  and `lithia::__lithion_access!("<hash>")`, which imports it as `lithia_access` or fails naming both
  hashes; both `#[doc(hidden)]`, behind `lithion-access`. The hash is sha256 of `outline.py`'s outline
  (public items, doc comments, constant values; no line numbers, bodies or private items), 8 hex digits.
- `outline.py` keeps constant values (`values`); `check.py`'s quick tier gains an `access` step.
  `Options::ports`, `Options::reads` are `pub(crate)`; `__private` loses `STATUS_PORT`, `FAILURE_PORT`.
- lithia's tests and the compare examples reach ports through the macro (compare's `ports` feature turns
  on `lithia/lithion-access`); `access.py` rewrites the old hash there. Trybuild `tests/access/stale.rs`.

## Evidence

- Hash `6e42f2a8`. Each edit to the surface at `682095d`, hashed and undone. Renames: `Port::VALUES` 62 →
  61, a doc comment reworded, a parameter renamed, a derive added to `Port`, a `pub fn` added to
  `PortSet`. Keeps the name: `Port::value`'s body (its assert message), a `pub(crate)` item, a plain
  comment above a public item, blank lines moving every line number, `options.rs` (outside the surface).
- A stale hash: `error: lithia's lithion access is now "6e42f2a8", not "00000000": review what changed
  in lithia's src/access, then name the new hash`. Without the feature: `cannot find '__lithion_access'
  in 'lithia'`, and the same for `__lithion_access_6e42f2a8`; rustdoc with `-D warnings` passes either way.
- `check.py full`: 322 tests, 62 loom models with and without the fast path, `access` included; P1, P3–P8
  caught (P5 retargeted to `changed.is_empty()`; P2 shares P1's edit and the loom suite).
- Callgrind against BASE / against `reserved`: deep +0.76% / −0.11%, broad +1.18% / −0.05%, diamonds
  +0.93% / −0.17%, tree +0.74% / −0.12%, avoidable +0.42% / −0.03%, create +0.15% / +0.03%.
- The cell, 8 ports × 4 readers: 30 096 one port changed, 144 016 all (29 845, 143 738 on the parent; the
  example's diff builds a `PortSet` port by port).

## Verdict

**Adopt, with `reserved`.** One import whose hash moves exactly when the surface's signatures, doc
comments or constants do; users of lithia alone reach nothing; within ±0.2% of the parent, the newtypes
compiling to the masks they replace. No exact pin (D, rejected); where lithion's macros expand (E) is
lithion's design.

## Pitfalls

- The hash does not see bodies (a behaviour change behind an unchanged signature renames nothing unless
  its doc comment says so), `Options` beyond its name (re-exported from outside the surface), or
  `outline.py`, whose format is in every hash: changing it renames every module, loudly, through `check.py`.
- Inner attributes in the surface's files are in the outline: lint attributes there renamed the module.
- A surface change is one `access.py` run and one commit in lithia, and a compile error in lithion until
  it names the new hash. Anyone can turn the feature on; their build breaks at the next surface change.

Full folder: research/ports/access/ at c1dd3ec
