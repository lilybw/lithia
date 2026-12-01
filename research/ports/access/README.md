<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# access

PH7 in [`HYPOTHESES.md`](../HYPOTHESES.md): how lithion reaches ports, and users don't. Round 1, a
stacked experiment.

## Parent

[`reserved`](../reserved/README.md), engine commit `d86acda`; it descends from `versions` and the
round's `BASE` (`fe01e12`). Results are given against both `BASE` and the parent.

## Hypothesis

The maintainer's decision (2026-12-01): each crate built on lithia gets an access module of its own,
named for that crate (`__lithion_access_<hash>`), whose name is a hash of its surface's outline, so
any crate that names it breaks loudly when the surface changes; a `lithion-access` feature compiles
it; ports are named by types, not bare `u64`s. Built that way:

- the port API leaves `__private`: `Options::ports` and `Options::reads` are no longer public, and the
  reserved ports are `Port::STATUS` and `Port::FAILURE` of a `Port` newtype, read in a `PortSet`;
- `lithia::__lithion_access!("<hash>")` imports the module as `lithia_access`, and with any other
  hash fails to compile with a message naming both;
- a script computes the hash from the outline of the module's files (public items, doc comments and
  constant values, no line numbers or bodies), writes the module and the macro, and `check.py` fails
  when they are stale, so a commit that changes the surface renames it;
- without the feature, nothing of it is public, and plain nodes cost what they cost on the parent:
  the engine is unchanged but for the types.

**Disproved** if a change to a signature, a doc comment or a constant of the surface leaves the name
as it was, if a change outside it renames it, or if plain nodes move beyond ±0.5% of the parent.

## Design

- `crates/lithia/src/access/ports.rs`: `Port` and `PortSet`, the surface's types; the engine uses
  them too, in place of its `PortMask = u64`.
- `crates/lithia/src/access/lithion.rs`: what lithion reaches: `ports`, `reads` and `Diff<K>`,
  spelled out as functions and aliases, not re-exports, so the outline is the contract; its doc
  comment describes `node!`'s hidden `__layer` option, which applies such functions to a node's
  options. As built it also re-exports `Options`, the type `__layer` hands over, so lithion needs
  nothing from `__private` for ports.
- `crates/lithia/src/access/generated.rs`, written by `.github/scripts/access.py`: the hashed module
  re-exporting `access::lithion` and the `__lithion_access!` macro, both behind `lithion-access`.
- `.claude/tools/outline.py` gains a mode that keeps constant values.
- lithia's own tests reach ports through the macro, as lithion will; the script rewrites the hash
  in their calls too.

## Files

[`change.diff`](change.diff) against `BASE`, [`change-from-parent.diff`](change-from-parent.diff)
against `reserved`; both leave out `research/` and the compare examples, which this branch moves to
the access module (their `ports` feature now turns on `lithia/lithion-access`).

## Guarantees

No behaviour changes; the API for crates on top moves and gains types.

## Results

**The name follows the surface.** The surface is `access/lithion.rs` and `access/ports.rs`; its hash
is now `6e42f2a8`. Each edit below was made to the files at `682095d`, hashed and undone:

| edit | renames |
| --- | --- |
| `Port::VALUES` from 62 to 61 | yes |
| a doc comment reworded | yes |
| a parameter renamed | yes |
| a derive added to `Port` | yes |
| a `pub fn` added to `PortSet` | yes |
| the body of `Port::value` (its assert message) | no |
| a `pub(crate)` item added | no |
| a plain comment above a public item | no |
| blank lines, so every line number moves | no |
| `options.rs`, outside the surface | no |

While building it, lint attributes (`#![cfg_attr(..., allow(dead_code))]`) in the surface's files
renamed the module, as the outline keeps inner attributes; they moved to `access/mod.rs`, outside it.

**A stale hash fails loudly.** `crates/test/tests/access/stale.rs` names `"00000000"`; trybuild
pins the error:

```
error: lithia's lithion access is now "6e42f2a8", not "00000000": review what changed in lithia's src/access, then name the new hash
```

`access.py` rewrites the old hash where lithia's own crates name it (tests, examples, this
`.stderr`), so a surface change is one command and one commit inside lithia, and a compile error in
lithion until it names the new hash.

**Nothing without the feature.** A crate depending on `lithia-core` without `lithion-access` gets
`cannot find '__lithion_access' in 'lithia'` and the same for `__lithion_access_6e42f2a8`. With it,
both are `#[doc(hidden)]`; rustdoc passes with `-D warnings` either way. `Options::ports` and
`Options::reads` are `pub(crate)`, and `__private` no longer exports `STATUS_PORT` or `FAILURE_PORT`.

**Checks.** `check.py full` passes (322 tests, 62 loom models with and without the fast path), its
new `access` step included; kept mutations P1 and P3–P8 are caught (P5 retargeted to
`changed.is_empty()`; P2 shares P1's edit and the loom suite).

**Cost.** From [`instructions/claude-cloud.json`](instructions/claude-cloud.json):

| case | BASE | access | against BASE | against `reserved` (`d86acda`) |
| --- | --: | --: | --: | --: |
| deep | 421 156 | 424 336 | +0.76% | −0.11% |
| broad | 4 102 795 | 4 151 011 | +1.18% | −0.05% |
| diamonds | 152 853 | 154 278 | +0.93% | −0.17% |
| tree | 43 960 | 44 287 | +0.74% | −0.12% |
| avoidable | 9 902 | 9 944 | +0.42% | −0.03% |
| create | 46 990 964 | 47 059 188 | +0.15% | +0.03% |

Against its parent every case is within ±0.2%: the newtypes compile to the masks they replace. The
8-port cell with 4 readers per port: 30 096 instructions with one port changed and 144 016 with all,
against 29 845 and 143 738 on the parent; the example's diff now builds a `PortSet` port by port.

## Conclusion

**Adopt, with `reserved`.** lithion reaches ports through one import whose hash moves exactly when
the surface's signatures, doc comments or constants do, users of lithia alone reach nothing, and the
engine costs what it did. What the hash does not see: bodies, so a change of behaviour behind an
unchanged signature renames nothing unless its doc comment says it; `Options` beyond its name, being
re-exported from outside the surface; and the outliner itself, whose output format is part of every
hash, so a change to `outline.py` that alters it renames every module (loudly, in the same commit,
through `check.py`). Anyone can still turn the feature on and name the hash; what that buys them is
a build that breaks at the next change to the surface.
