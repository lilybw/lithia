<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# combine-subnode-path: tell-on-change (O12), then reader-stamp (R4), on subnode-readers (O11) and whole-version (O13)

Branch `research/rc3-optimizations/combine-subnode-path`, from `BASE` (`8ecc78c`). A combination
(PROTOCOL.md, phase 5): two adopted experiments as the partners, and two candidates measured one at a
time on top of them, so each increment is known before adoption.

- **Partners, adopted:** `subnode-readers` (O11: a write of a plain source reaches only the children
  reading a sub-node it changed) and `whole-version` (O13: a whole reader tests its parent's version, not
  every sub-node).
- **Candidates:** `tell-on-change` (O12: the `told` lock taken only where a status can change; *combine*,
  about 100 instructions a write, too small alone) and `reader-stamp` (R4: one told slot for a reader of
  both status sub-nodes; *reject* alone, "worth trying again only on top of O11").

Three steps, one commit each: **P** = `BASE` + O11 + O13; **P + O12**; **P + O12 + R4**. Each is measured
against the step before it, and the last against `BASE`.

## Hypothesis

The harness cases these touch: `store` and `store-outputs` (a write to one of 32 sub-nodes of a plain
source, 4 of its 128 readers reading that sub-node), `store-all` (all 32 written), `cell` (a derived node
with 32 value sub-nodes, 128 readers of one each, one changed a run) and `cell-outputs` (the same as a
derived host-node of 32 outputs, each reader reading its output's sub-node and both status sub-nodes).
Repeated counts of one build spread by about 1% on these cases (store at `BASE`: 57.7 k to 58.9 k across
the four experiments' counts), so an increment of a few hundred instructions is judged by the trace's
functions, not by the whole case.

**P against `BASE`** (`p-vs-base`). The partners touch different files and should add up: O11's figures
(`store` 57 670 → 36 369 instructions, −36.9%; `store-outputs` −40.5%; time 0.64 and 0.63 at one CPU;
allocations per write 17 → 12; `create` −5% in the allocator), and nothing from O13, which no harness
case reaches (no whole reader of a node with sub-nodes). Disproved as a composition if `store` or
`store-outputs` falls by less than 30% in instructions, or a case neither partner moved alone moves
beyond noise.

**O12 on P** (`o12-on-p`). As alone: `Header::tell_ports` (64 instructions exclusive a call at `BASE`)
leaves the paths of `store` (a plain source's write no longer tells) and `cell` (a derived node's release
finds its status unchanged without the lock), about −100 instructions a write in `store`, `store-all` and
`store-outputs`, and about −90 a release in `cell` and `cell-outputs`; one `told` lock fewer each. On P the
saving is the same in instructions and a larger share (`store` about −0.3% of 36.4 k against −0.2% of
58 k), still inside a whole count's spread; time within noise at one and two CPUs. Cases without
sub-nodes do not move.
- Disproved if the trace still shows `tell_ports` on `store`'s or `cell`'s path, or `store` falls by less
  than 50 instructions a write, or a case without sub-nodes rises beyond noise.

**R4 on P + O12** (`r4-on-o12`). R4 alone saved about 15 instructions a release of a reader of an output
(`Ports::stamp_for`, 84 → 69 a reader) and cost about 4 a release of a reader of value sub-nodes alone
(56 → 60); `store-outputs` −1.8 k and `cell-outputs` −2.1 k, `store` +0.5 k and `cell` +0.7 k, all 128
readers released at each. On P the number of releases changes, not their price:
- O11 filters a plain source's writes, so `store-outputs` releases 4 readers a write, not 128: R4's saving
  there falls to about 4 × 15 = 60 instructions, and `store`'s cost to about 16. Both within noise.
- O11 does not filter a derived node's releases: `cell-outputs` still releases all 128 readers of outputs
  (about −1.9 k, −2%) and `cell` all 128 readers of one sub-node (about +0.5 k, +0.8%), as alone.
- So the retry's premise does not hold for the harness: on top of O11 the slot keeps its saving only
  where O11 filters nothing, and its cost there too. Expected: `cell-outputs` −1.5 k to −2.5 k, `cell`
  +0.3 k to +0.9 k, the store cases within noise; time within noise everywhere.
- Disproved, as the retry it is, if `cell-outputs` falls by less than 1 k instructions an iteration
  (`stamp_for` less than 8 a reader), or `store-outputs` falls by more than 1 k, which would mean O11's
  filter leaves more readers of outputs released than it should. Adopted only if the saving on readers
  of outputs outweighs the cost on readers of value sub-nodes in the trace, and no case is slower beyond
  noise.

**The whole combination against `BASE`.** About the sum: `store` and `store-outputs` −37% to −41% in
instructions and 0.63–0.65 in time at one CPU; `cell-outputs` about −2% and `cell` within ±1% (O12's
saving against R4's cost); `create` about −5%; every other case within noise.

## Design

- **P.** The engine and `docs/tla` changes of `subnode-readers` (commits `98a73fc`, `8faadc9`, `4de0173`,
  `553f364`, with their kept TLA+ mutations S64–S70 in `.github/scripts/tla_mutations.py`) and of
  `whole-version` (`0520c12`), taken as diffs against `BASE`, without their research folders. They change
  different files. Where they meet: O11 stores each subscriber's `Read` mask at the parent, and O13 marks
  a whole read's mask as `WHOLE` (`PortSet::VALUES`) instead of the parent's own sub-nodes; a write names
  only the parent's own sub-nodes, so either mask meets the same writes.
- **O12** (`7cc500c`). Meets O11 in `deliver_framed`, where O11 tells each written node's status and sends
  a write that told to every child, and O12 skips telling for a plain source. Merged: a plain source's
  write tells nothing and always filters; any other written node tells and reaches every child, as
  under O11. Its loom model (`a_reader_of_an_output_is_told_its_hosts_last_status`) comes with it.
- **R4** (`5b64948`). Meets O13 in `PortVersions`, where each adds one slot after the status sub-nodes':
  O13 the version, R4 the newest told stamp. Merged: four slots after the value sub-nodes (status,
  failure, version, told); `set` writes the version when a change names a value sub-node and the told
  slot when it names a status sub-node; `newest` takes the version for a `WHOLE` read, and otherwise loops,
  taking the told slot where the loop reaches both status sub-nodes. Its unit test comes with it.
- Every resolution that changes either side's logic is noted under As built.

## Guarantees and the boundaries at risk

The candidates' and partners' own arguments carry over (their READMEs, Guarantees); what the combination
adds is where they meet.

- **§7.6, every release carries a told change; a delivery that told reaches every child.** O11 widened a
  plain source's write to every child when its delivery told a status; with O12 such a write never tells,
  so it always filters. That holds only if a plain source's status cannot change while it lives (O12's
  argument: `Ready` until disposal, which tells through `close_served`). The TLA+ models let a source
  tell at any write (`MCPortsReachTold`, `MCPortsReachToldBody`), a superset of the engine.
- **§7.6, the version is the newest sub-node's stamp; a told status reaches readers of the status
  sub-nodes.** Two slots beside each other, each written after the sub-nodes it summarizes with Release
  stores and read with Acquire loads; the layout change must not shift any slot the other reads.
- **§7.2, framing and releasing** (O11) and **§11.4 step 1** (O12's lock-free test): as in their
  experiments.
- **Boundaries at risk:** stated behaviour (validation cases, edge tests, the differential test);
  concurrency (loom with and without the fast path, O12's model added); the TLA+ models, each at the
  count O11's branch recorded, no model moving for O12, O13 or R4; every kept mutation still caught,
  O11's TLA+ mutations S64–S70 included; nothing leaks; the access module's surface unchanged (none of
  the four touches it).
- **Guard variables at risk:** a node with sub-nodes keeps two more slots (16 bytes in its versions'
  allocation, not the node record); O11's subscriber entry grows from 16 to 24 bytes (the allocator shift
  O11 saw in `create`); the cases O11 filters nothing for (`cell`, `cell-outputs`, `store-all`) pay R4's and
  O13's tests at every release; the tail and time at two CPUs, where O11 alone overlapped in `store`.

## As built

Three commits on `BASE`, each one step:

| step | commit | what |
|---|---|---|
| P | `104dfa3` | `subnode-readers` and `whole-version`, their engine and `docs/tla` changes as diffs against `BASE`, and S64–S70 |
| P + O12 | `46249af` | `tell-on-change` merged three ways onto P, its loom model with it |
| P + O12 + R4 | `b1f3d51` | `reader-stamp`'s `PortVersions` merged by hand onto P + O12, its unit test with it |

- **P.** Applied without conflict; each file equals its experiment's. O13's `WHOLE` mask reaches O11's
  subscriber entries through `reads_of`, unchanged: a plain reader's entry holds `PortSet::VALUES` where O11
  alone stored the parent's own sub-nodes, and a write names only those, so both meet the same writes.
- **O12 on P, `deliver_framed`** (the one conflict). O11 told every written node and widened the write to
  every child when it told or was not a plain source; O12 skipped telling for a plain source. Merged: a
  written node that is not a plain source tells and is widened to every child; a plain source neither
  tells nor widens. This drops O11's branch for a plain source whose delivery told, which by O12's
  argument never happens (its status is `Ready` until disposal, told by `close_served`). Under O11 alone
  that branch was the only way a told status reached the readers of a source's other sub-nodes; here
  it relies on O12's argument instead. `docs/tla/README.md` now says the models' telling delivery of a
  source is a superset of the engine; no model changed.
- **R4 on P + O12, `PortVersions`.** O13 and R4 each added one slot after the status sub-nodes' and named
  it the last. Merged: `EXTRA` is 4, the version's slot second to last and the told stamp's last; `set`
  writes the version when a change names a value sub-node and the told stamp when it names a status one
  (R4 tested `changed`, here `known`, the same bits for status sub-nodes); `newest` returns the version
  for a `WHOLE` read before R4's loop, which otherwise runs as R4 built it. Neither side's rule changed.
