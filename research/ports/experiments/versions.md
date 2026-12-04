<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# PH1 `versions`: one value, a version per port, the filter on the child's side

Branch `research/ports/versions` (tip `1e37724`, engine `896b7d5`) from BASE `fe01e12`; begun on
`research/scheduling/rc2` at `fa569be` after [`parent-filter`](parent-filter.md), rebased with its history.

**Hypothesis** (after the first attempt). A value the product of its ports, a diff naming the ports a
commit changed, a stamp per port, a child taking from each release only its ports' change: a port reader
runs only when a port it reads changed and loses no change (spec §7, port by port); plain nodes within
±0.5%; one changed port of P costs about one reader's run. *Disproved if* a plain case moves beyond +1%
that no layout or inlining explains, or a filtered release can lose a change.

## Change

- `graph/ports.rs` (`Ports`, `PortVersions::{set, newest}`, `stamp_for`), a pointer in `graph/header.rs`,
  `graph/node.rs`, `expand/create.rs`, `options.rs`, `api.rs`, the macro's options; in `protocol/propagate.rs`
  `release_children`, the recovery test `parents_changed_since`, `frame_child` made `#[inline(always)]`.
- `Options::ports(count, diff)`, up to 64 ports, the diff a third kind of comparator (`Equals::ports`);
  `Options::reads(&[mask])` per dependency; both through `node!`'s hidden `__layer`. A commit stores each
  changed port's stamp (`Release`) before the node's version and releases after; a reflow changes all.
- A partial reader keeps the mask and an `Arc` of the parent's versions and takes, for the carry,
  `newest(mask)` capped at the carry, or none if that is older than the carry and its last run started
  after it (*seen and older*) or the release carries none. Framing, `Release`, `Carry`, the drain, settle,
  the walk cut-off and chain roots are untouched.
- TLA+ on `rc2-tla`'s spec: `Ports`, `Reads` (`{}` in old models); `ScopeConsistent`, `AbsorbedReleased`,
  `DeferSeen` port-aware; `PortsPrecise` new.

## Evidence

- TLA+ in `ci.yml`, states/depth on this spec (nightly's differ): `MCPorts` 81 718/71, `MCPortsCut`
  479 857/45, `MCPortsAsync` 85 321/42, `MCPortsDerived` 12 944/75, `MCPortsRecover` 5 971/53; ten old
  models rerun, counts unchanged. No release filter fails `PortsPrecise` on four within 3 s; no recovery
  filter, on `MCPortsRecover`; filtering all away fails `ScopeConsistent` or `AbsorbedReleased`; none for
  every seen change, `AbsorbedReleased` on `MCPortsAsync` (4 628 states) and `MCPortsCut` (19 066).
  Racing `MCPorts` did not finish in 28 min.
- Edge tests `edge/ports.rs` (no release filter fails three, no recovery filter one); loom
  `racing_writes_to_two_ports_run_each_reader_once`, 5 277 interleavings at three preemptions; kept
  mutations P1–P4; `check.py full`: 319 tests, 62 loom models with and without the fast path.
- Callgrind, instructions per iteration against BASE: deep +0.17%, broad +0.55%, diamonds +0.82% (+0.7%
  to +1.0% over three runs), tree +0.33%, avoidable −0.10%, create +0.16%.

| per write (runs) | ports | plain value | projections |
| --- | --: | --: | --: |
| 1 of 8 / 1 of 64 ports change, a reader each | 14 304 (1) / 25 683 (1) | 43 182 / 269 888 | 48 876 / 283 448 |
| 8 / 16 / 64 of 64 change | 56 313 / 88 107 / 278 428 | 269 899 / 271 025 / 273 957 | 308 572 / 344 834 / 539 122 |
| create and drop, P = 8 / 64 | 179 825 / 1 358 447 | 157 788 / 1 274 363 | 335 972 / 2 572 211 |
| cell of 8 ports × 4 readers, 1 / 8 change | 29 516 (4) / 142 641 (32) | 138 731 (32) / 140 523 | 64 477 (12) / 183 604 (40) |

- Per port per commit about 9 instructions (13 if all change); per reader of an unchanged port about 200
  (900 before loops walked only set bits), a run about 4 000; all ports changing +1.1% (16) to +1.6% (64)
  over a plain value; creation +6.6% at 64. Memory: +8 bytes a node; ports a 24-byte box and an `Arc` of
  32 + 8 per port; a partial reader a 24-byte box and 16 per parent.

## Verdict

**Adopt**, with the seen-and-older rule, behind a hidden API (PH7), after rc.2's absorbed-change fix.
Plain cases within ±0.5% but diamonds, under the +1% bound: a header pointer and a load and branch per
release and commit. One changed port of 64 costs a tenth of a plain value. PH5, PH6 left for later.

## Pitfalls

- Seen and older: an unchanged port's old stamp joins the reader's run in flight and `flush` waits on an
  unrelated reader (`a_write_to_one_port_does_not_wait_for_a_reader_of_another`, P4). Whatever rc.2's fix
  counts as absorbed, a port reader counts only its ports' changes.
- The cap is semantics, not safety: without it `MCPortsCut` had 546 247 states against 530 977 (before
  the rule above), no property failed, loom passed. A torn read across ports only raises `newest`.
- Layout: `frame_child` lost its inlining as `propagate.rs` grew (+1% on diamonds); the diff as a field
  grew `Node<u64>` by 16 bytes to 992, past glibc's 1 024-byte large-bin boundary (+1.9% on create).

Full folder: research/ports/versions/ at c1dd3ec
