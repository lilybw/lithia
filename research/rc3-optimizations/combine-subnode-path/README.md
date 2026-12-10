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
  argument never happens (its status is `Ready` until disposal, told by `close_served`): the change of
  logic on O11's side is that a plain source's write now filters without asking. `docs/tla/README.md`
  now says the models' telling delivery of a source is a superset of the engine; no model changed.
- **R4 on P + O12, `PortVersions`.** O13 and R4 each added one slot after the status sub-nodes' and named
  it the last. Merged: `EXTRA` is 4, the version's slot second to last and the told stamp's last; `set`
  writes the version when a change names a value sub-node and the told stamp when it names a status one
  (R4 tested `changed`, here `known`, the same bits for status sub-nodes); `newest` returns the version
  for a `WHOLE` read before R4's loop, which otherwise runs as R4 built it. Neither side's rule changed.

## Results

**Correctness.** `check.py full` passed at every step: P 353 tests, loom 69 and 69 with and without the
fast path; P + O12 353, loom 70 and 70 (O12's model); P + O12 + R4 354 (R4's unit test), loom 70 and 70.
TLC `--tier quick`: 69 of 69 at their recorded counts on P and on P + O12 + R4. The run on P + O12 was lost
to a restart of the machine; its `docs/tla` is the same as the last step's, which R4 does not touch. No
count moved and no model changed beyond O11's.

The machine was shared with another experiment's measurements throughout, taking turns on its CPU lock
run by run, so timings at two CPUs are noisier than the round's earlier ones.

**Each increment against the step before**, from the profiling suite (`run.py --stages times,trace`,
three interleaved repeats; [P against `BASE`](profile/p-vs-base/diff.md),
[O12 against P](profile/o12-on-p/diff.md), [R4 against P + O12](profile/r4-on-o12/diff.md)). Instructions
are the trace's per iteration; time is the ratio of medians, ≈ where the fastest-to-slowest ranges
overlap:

| case | P vs `BASE`: instructions, time 1 / 2 CPUs | O12 on P | R4 on P + O12 |
|---|---|---|---|
| store | −38.6%, 0.50× / ≈0.72× | −1.0%, ≈0.83× / ≈1.50× | −2.8%, ≈0.99× / ≈1.30× |
| store-outputs | −41.4%, 0.63× / ≈0.63× | −0.8%, ≈1.01× / ≈1.08× | +1.1%, ≈0.99× / ≈1.03× |
| cell | −0.5%, ≈0.98× / ≈0.99× | −1.4%, ≈1.01× / ≈1.03× | +0.6%, ≈1.02× / ≈0.87× |
| cell-outputs | +0.9%, ≈1.04× / ≈1.02× | −0.4%, ≈1.02× / ≈0.45× | −2.9%, ≈0.93× / ≈1.78× |
| store-all | +0.4%, ≈0.85× / ≈0.89× | −0.1%, ≈0.91× / ≈0.86× | −0.0%, ≈0.95× / ≈1.00× |
| create | −5.6%, ≈0.98× / ≈0.99× | −0.3%, ≈1.29× / ≈0.91× | −0.2%, ≈1.13× / ≈1.07× |

Every other case is within noise in time at each step, and within ±1% in instructions but for
`store-split` (+2.2%, O12) and `store-create` (+1.3%, P). Allocations move only at P: `store` and
`store-outputs` 17 → 12 a write. A whole case's trace carries ±500 to 900 instructions an iteration of
lock contention and timer calls that differ between runs (`Mutex::lock_contended` alone: −903 in `store`
at R4, +560 in `store-split` at O12, −554 in `cell` at O12), so the increments are read from the engine's
own functions, exclusive instructions per iteration:

- **P:** as O11 alone in the cases it filters: `store`'s `Ports::stamp_for` 7 168 → 236 and
  `release_children` 10 517 → 721, `store-outputs`' `stamp_for` 10 752 → 348, the subscriber walk 6 837 →
  3 236. In the cases it does not filter, `stamp_for` rises by 384 (`cell` 7 174 → 7 558, `cell-outputs`
  10 758 → 11 142): 3 instructions a release of each of the 128 readers, O13's compare of the mask with
  `WHOLE`, which `whole-version`'s whole-case counts could not resolve. `deliver_framed` +208 (O11's
  sub-nodes per write).
- **O12 on P:** `Ports::tell` (59) leaves `store`, `store-outputs`, `cell` and `cell-outputs`;
  `deliver_framed` falls by 26 in the store cases and 14 in the cell cases; the deliver loop's collect
  moves out of `from_iter_in_place` (−135) into `upgrade_nodes` (+90) in every case that writes. About
  −130 instructions a write of a source with sub-nodes and −120 a release of a derived node with them, as
  predicted. Nothing moved in the engine's functions of a case without sub-nodes; `store-split`'s +2.2% is
  `lock_contended` (+560) and the timer.
- **R4 on P + O12:** `stamp_for` in `cell-outputs` 11 142 → 9 094 (−2 048; 87 → 71 a reader of an output),
  in `cell` 7 558 → 7 942 (+384; 59 → 62 a reader of one sub-node), in `store-outputs` 348 → 284 (−64), in
  `store` 236 → 248 (+12); `PortVersions::set` +10 in `store-outputs`. Each within the predicted range.

**The whole combination against `BASE`**, the round's harness ([instructions/cloud.json](instructions/cloud.json),
counted on the engine of `b1f3d51`, and two recounts of the cases that moved):

| case | three counts | median |
|---|---|---:|
| store | −38.1%, −37.0%, −39.1% | −38.1% |
| store-outputs | −42.8%, −42.6%, −42.7% | −42.7% |
| create | −5.4% | −5.4% |
| cell-outputs | −0.6%, −2.4%, −1.6% | −1.6% |
| cell | +3.0%, +1.3%, +2.4% | +2.4% |
| store-split | +2.0%, +0.0%, +0.3% | +0.3% |
| store-create | +1.3%, +0.3%, −0.2% | +0.3% |

Every other case −0.4% to +0.5% (one count). Attributed (`survey/profile_run.py`, `survey/callgrind_cost.py`
on the two binaries): `cell` 66 204 → 67 117 (+913), of which `stamp_for` 7 174 → 7 942 (+768, O13's and R4's
384 each) and `deliver_framed` 648 → 842 (+194); `cell-outputs` 92 156 → 89 534 (−2 622), `stamp_for`
10 758 → 9 094.

**Time** ([cloud/ab.json](cloud/ab.json), five interleaved repeats): `store` 8.8 → 5.7 µs at one CPU (0.65,
beyond noise) and 8.9 → 5.8 µs at two (0.65, overlapping); `store-outputs` 8.9 → 5.9 µs (0.66) and 11.3 →
5.7 µs (0.51), both beyond noise. Every other case within noise at one and two CPUs (`cell` 10.1 → 10.2 and
10.9 → 11.1 µs, `cell-outputs` 12.8 → 12.7 and 16.3 → 14.6 µs, `store-all` 66.5 → 66.5 and 138.9 → 139.9 µs).
The 99th percentile of `store` 12.0 → 8.2 µs and of `store-outputs` 16.1 → 8.0 µs at one CPU; allocations
of both 17 → 12 a write.

**Guard variables.**

- *Instructions:* `cell` rises, +2.4% (median of three counts, +1.3% to +3.0%; attributed +913, 1.4%): every
  release of a reader of some sub-nodes of a derived node now pays O13's compare and R4's test, 56 → 62
  instructions in `stamp_for`, and O11's `deliver_framed` 194 more. Its time does not move beyond noise.
- *Tail:* at two CPUs the 99th percentile of `cell` (26.2 → 33.3 µs), `cell-outputs` (84.0 → 116.3 µs) and
  `store-projections` (71.0 → 102.4 µs) rose, each inside `BASE`'s own range over the round's 21 timed runs
  (24–90, 63–149 and 48–196 µs); `deep`'s (88.6 → 96.9 µs) is just above its range (68–88 µs), in a case
  with no sub-nodes whose instructions moved −0.1%. `create`'s at one CPU, 7.5 → 9.5 ms, is inside
  `BASE`'s 6.8–10.3 ms.
- *Allocations:* unchanged at one CPU but for the store cases; at two CPUs `broad` 317.8 → 373.9 and
  `cell-outputs` 89.1 → 91.8, just above `BASE`'s range over the round (303–365 and 89.0–91.4), counts that
  depend on which thread frees.
- *Sizes:* the node record is unchanged; a node with sub-nodes keeps two more slots (16 bytes) in its
  versions' allocation and one `AtomicU32` more in its `Ports` box; a subscriber entry is 24 bytes (O11).
- Compile time and the longest single call were not measured: none of the four changes `node!`'s
  expansion (O13 adds one compare to `new_node`) or what letting go of a graph frees.

## Conclusion

**P** composes as its partners measured alone: `store` −38.6% and `store-outputs` −41.4% in instructions,
0.50 and 0.63 in time at one CPU, nothing else beyond noise. Found: O13's mark is not free for other
readers; its compare costs 3 instructions a release of every reader of a node with sub-nodes where O11
filters nothing (`cell`, `cell-outputs` +384 each).

**tell-on-change (O12) on P: adopt.** Its hypothesis held where it can be seen: `Ports::tell` leaves the
paths of all four sub-node cases, about −130 instructions a write and −120 a release, no case without
sub-nodes moves in the engine's functions, and nothing moves in time, which this machine cannot resolve
at that size. On top of O11 it also settles O11's rule for a plain source: its write never tells, so it
always filters, which rests on O12's argument that a plain source's status changes only at disposal. The
TLA+ models still let a source's delivery tell (a superset); they need no change.

**reader-stamp (R4) on P + O12: adopt, by its pre-registered rule; within noise in time.** Its retry held
by its own measure (`cell-outputs` −2 048 in `stamp_for`, required 1 k; `store-outputs` −64, under 1 k),
and its saving on readers of outputs outweighs its cost on readers of value sub-nodes (+384 in `cell`, +12
in `store`). But the premise of the retry did not: O11 takes away R4's saving on a plain source's outputs
(`store-outputs` releases 4 readers a write, not 128) and leaves its cost and saving on derived nodes,
which O11 does not filter, as they were alone. What R4 gains in the combination is the derived host-node
reading through outputs; what it costs is the derived node read through some sub-nodes. Its own question
remains the cheaper route: if an output's reader needed only the failure sub-node (spec §3.7 rules 5 and
7), it would load two stamps with no slot and no test.

**The combination against `BASE`:** `store` −38% and `store-outputs` −43% in instructions, 0.65 and
0.51–0.66 in time, the 99th percentile down by a third and a half, five allocations fewer a write; `cell-outputs` −1.6%,
`create` −5.4%; `cell` +2.4% in instructions, within noise in time. No case is slower beyond noise.
Guard variables worse: `cell`'s instructions (O13's compare and R4's test in `stamp_for`, O11's
`deliver_framed`); the two-CPU tail figures above, inside `BASE`'s own range but for `deep`'s, which has no
sub-nodes.

Found on the way:

- A derived node's releases are where the remaining costs and savings of the sub-node path sit, since O11
  filters only a plain source's writes; filtering a derived node's uncounted releases (O11's second step)
  would shrink R4's saving and O13's and R4's costs alike.
- The profiling suite's whole-case traces differ between runs by the lock contention callgrind's thread
  schedule produces (±500 to 900 instructions an iteration here); an increment of a few hundred
  instructions is read from the engine's own functions.
