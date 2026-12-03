<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# What the ports adoption pull request must carry

Ports reach `nightly` as one pull request from a `verify/ports` branch, after rc.2 and its open fixes
(the absorbed-change finding above all, whose arm of `release_children` the port filter shares). It
carries what the experiments judged *adopt*, combined from `nightly`, with:

- the spec: a section on ports as a mechanism for crates built on lithia, what a filtered release
  hands a reader, and the reserved ports; a CHANGELOG row; the PDF;
- `docs/tla`: the port constants and models, on whatever `docs/tla` rc.2 ends with, every old count
  kept, and the racing `MCPorts` run in `extended.yml`;
- the edge tests, the loom model and kept mutations P1–P8;
- `access.py` with its `check.py` step, `outline.py`'s values mode, and the stale-hash trybuild case;
- `check.py full`, the extended run, and `measure.py overhead` against `nightly` within ±0.5%;
- the API decided below.

## PH7: how lithion and lita reach ports, and users don't

Rust has no visibility between two crates short of `pub`: whatever lithion's code, or the code its
macros expand to in a user's crate, can call, a user's crate can call too. Cargo has no feature a
dependent cannot turn on (see [the survey](survey/literature.md)). So no arrangement of two crates
makes direct use impossible; what can be had is that direct use is never accidental and never lasts.

| option | users of lithia alone | users of lithion | lithion's cost | verdict |
|---|---|---|---|---|
| A. `#[doc(hidden)] pub mod __private`, semver-exempt (today's `__private`) | can call it | can call it | none | weakest: one search away |
| B. A non-default Cargo feature (`cells`) compiling the port API | absent unless they turn the feature on | present (features unify) | names the feature | keeps it out of plain lithia builds |
| C. The module's name carries lithia's version (`__cells_1_0_3`), written by `build.rs`, as serde's `__private225` | any use breaks at every release | the same | updates one path per release, in lockstep | makes adoption never last |
| D. `lithion` pins `lithia-core = "=x.y.z"` and checks a `PORTS_ABI` constant at compile time | — | — | a release in lockstep with lithia's | keeps lithion right, deters nothing |
| E. lithion's macros expand to lithion's own private module, never to lithia's | — | users' code never names lithia's port API | a forwarding layer | keeps the port API out of user crates' expansions |
| F. `--cfg lithia_cells`, as `tokio_unstable` | absent | absent unless the final build sets it | every lithion user sets a rustc flag | rejected: puts the cost on lithion's users |
| G. The cell kernel inside `lithia-core`, behind feature B, ports `pub(crate)`; lithion the macros and docs on top | absent | only lithion's public cell API | lithion's runtime core moves into lithia's repository | the only true guarantee |

**Decided** (the maintainer, 2026-12-01): B, and C with a hash of the surface's outline for the
version, per crate on top: `lithion-access` compiles `__lithion_access_<hash>` and the
`__lithion_access!` macro that names it, so the module moves exactly when its surface does, not at
every release. Built in [`access`](experiments/access.md). **D is rejected** (the maintainer, 2026-12-01): lithion's
nightly runs on lithia's latest by default, and the hash is what keeps them in step. **E is
lithion's design**, not lithia's: whether `cell!` expands to lithion's own forwarding module or to
lithia's access module changes nothing in lithia. Either way users keep using lithia, lithion and lita
independently or together, as they see fit (the maintainer, 2026-12-01), `node!` included.

The recommendation before that decision: B + C + D + E. The port API exists only when lithion turns on `cells`; it lives
in a module whose name changes with every lithia release, so nothing outside the lockstep pair
compiles against it for long; lithion pins lithia exactly and asserts the ABI constant; and lithion's
macros call lithion, which calls lithia, so a user never sees the path in an expansion. It is
serde's arrangement with `serde_derive`, plus a feature gate. G is the one way to make direct use
impossible, at the price of moving lithion's runtime core into lithia; worth it only if B + C proves
leaky in practice. lita reaches ports through lithion's `cell!`; if it needs lithia's port API
directly, it joins the lockstep the same way (the feature, an exact pin, the ABI check).
