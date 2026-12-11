<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Adoption

What the round's adoption carried onto `research-and-development` (PROTOCOL.md, phase 5), the maintainer's
decisions as the experiments reported, and what is still open. Each experiment is summarised in
[experiments](experiments/README.md); the folders the decisions below cite are in the hub's history at
`617fe7a`.

## Reached research-and-development: 1.0.0-rc.3, merge `4242d12`

`verify/rc3-adoption` merged into `research-and-development` as `4242d12` on 2026-12-10, after the full
verification (below, Adopted). It is 1.0.0-rc.3.

| experiment | hypothesis | commit on `verify/rc3-adoption` |
|---|---|---|
| [combine-subnode-path](experiments/combine-subnode-path.md) | O11, O13, O12, R4 | `e0abaea` |
| [combine-children](experiments/combine-children.md) | O16, O20 | `85929d9` |
| [subnode-allocs](experiments/subnode-allocs.md) | O14 | `32215ed` |
| [emit-once](experiments/emit-once.md) | R1 | `0834c52` |
| [stream-flag](experiments/stream-flag.md)'s finding | R5 | `2d55ace` (an output's stream no longer flags its host-node) |
| [lock-free-reads](experiments/lock-free-reads.md) with [inline-reads](experiments/inline-reads.md) | O19, R2 | `51c52ba` |
| [in-place](experiments/in-place.md) | O15 | `ac30e6b` |
| [plain-call](experiments/plain-call.md) | O3 | `8aaaee6` |
| [outside-write-allocs](experiments/outside-write-allocs.md) | O6 | `d674c59` |
| [token-lists](experiments/token-lists.md) | O21 | `896b501` |
| [erased-bodies](experiments/erased-bodies.md) | O22 | `1f3212c` |
| [record-size](experiments/record-size.md) | R3 | `ae2c7a5` (its size test ignored: the record is 1 024 bytes) |
| [creation-sweeps](experiments/creation-sweeps.md) | O1 | `c1353de`, removed by `4908a3e` |
| [drop-wakes](experiments/drop-wakes.md) | O18 | `6e0d012`, removed by `4908a3e` |
| ownership's counted support with its repair, drops inline; the cascade mark | — | `9e91be6`; `3b5ab30` |

Fixes found on the way, in the same merge: an output's value stamped before any reader can see it
(`9d0728e`), a primitive's lock-free write ordered against a new stream's flag (`61ae408`), a dependency
used only through field paths classified by them (`f631d37`). Not adopted: stream-flag's own flag (R5),
records-by-reference (O4), heavy-spread (O8); second-cpu (O17) was a measurement.

## Still open

- **mesh-create** (+49.7% instructions, ≈1.49× at one CPU against BASE): one trial per node let go, each
  claiming about 17 nodes, quadratic in the mesh. **write-loop** +5.7% instructions. Recorded on
  `research/ownership/main` for rc.4 ([baseline-adopted](experiments/baseline-adopted.md)).
- **hub-drop's allocations** (+6.3%): `keep_to_end(vec![me])` in `support.rs`, a one-element `Vec` per node
  support lets go. Recorded on `research/ownership/main` for rc.4.
- **The profiling report's "in" column** names the wrong case for a function some cases lack
  (`suite/report.py`); the figures are right. For rc.4.
- **The node record's size**, 1 024 bytes since the adoption, past glibc's small requests:
  `research/node-size`.
- **erased-bodies' compile stage** was to be timed again on a quiet machine before the full verification;
  no such timing is recorded here, and the new baseline did not compare compile times with BASE.
- **Unmodelled** (subnode-readers): a body's write changing only some sub-nodes of a source that tells, a
  generator writing such a source, and filtered releases of derived nodes, which are not built.
- **Two orderings of the word cell** that loom 0.7 cannot exercise (lock-free-reads): the reader's first
  acquire, the writer's last release; argued from C11, not model-checked.

## Decided as experiments reported

- **emit-once (R1):** adopt. The maintainer (2026-12-05): a derived host-node's `equals` runs at the emit,
  inside the body's poll, and an `emit` inside a comparator panics; spec §3.7 says so. A source host-node
  still compares at the land, since a write may come in between (rule 4, Case CB). Its two mutations
  (a second emit compared with the cell's value; a source host-node comparing at the emit) become kept
  mutations.
- **drop-wakes (O18):** decided at adoption. The 1 ms linger of a drop thread that drained twice within 1 ms
  is a time constant; the cap on extra drop threads at the available cores is not. The combined experiment
  measures it against a wake rule without a clock, and spec §10.3's wording follows the choice.
- **stream-flag (R5):** rejected for its saving (9 instructions a changed output), but sound and free: it may
  ride with emit-once. Found with it: at `BASE` an output's stream sets its host-node's `streamed` flag, so
  the host's own changes take the change sender's lock for nothing; fix that at adoption.
- **record-size (R3):** adopt, with its test that the node record's allocation stays at or under 1 000 bytes
  (glibc's 1 008-byte chunk; one more word reaches its slower path).
- **children-reserve (O16), subnode-allocs (O14), whole-version (O13), in-place (O15):** adopt. children-reserve
  costs `cell-outputs` 2–3% in glibc (`malloc_consolidate` before a 2 KiB request); measure it with emit-once
  and under mimalloc.
- **tell-on-change (O12), subscriber-list (O20):** combine, each too small alone (store −0.6% and −1.6%);
  subscriber-list sizes children-reserve's list exactly and frees many children faster than `BASE`.
- **reader-stamp (R4):** rejected; retry only on top of O11.
- **Spec text to settle at adoption** (from these experiments): §11.4 step 1 and §15 say the value cell's
  lock covers only a clone or a pointer swap, but values are moved or copied in place under it (up to 32
  bytes at `BASE`, larger with in-place); §11.4 step 1 does not name the `told` lock; §7.6 could say a diff
  names only the node's own sub-nodes; §3.7 rules 5 and 7 do not say whether an output's reader needs the
  status sub-node as well as the failure sub-node.
- **Harness gaps:** no case has a reader of a whole node with sub-nodes, or a reader of several parents with
  sub-nodes; whole-version measured with a scratch bench ([whole-version](experiments/whole-version.md)).
- **plain-call (O3):** adopt (deep −15.5% instructions, 0.91 in time at one and two CPUs). Spec wording to
  follow, no change in behaviour: §11.4 step 4 (a paused host's runs wait where they are, the fast path
  closed), §10.3 (drops gathered per host poll, nested gathers).
- **outside-write-allocs (O6):** adopt (7 → 1 allocation an outside write; avoidable −12.7%). Weakened, per
  thread and bounded, for the maintainer: a thread keeps its fast path's last reset control (a weak node
  reference and its scope's `Arc`) until its next run, and an emptied queue buffer of up to 64 entries; a
  written node held elsewhere is released at once, with the race `Work::keep` accepts for children.
- **records-by-reference (O4):** rejected (deep −1.0%): the profile's "collections and moves" is mostly
  inlined collection code, not copies.
- **subnode-readers (O11):** adopt (`store` −37% instructions, 8.9 → 5.7 µs; p99 22.7 → 8.5 µs; 62 fields
  4.3 → 2.6 µs). Spec §7.6 gains: a write reaches only the children reading a sub-node it changed, unless it
  tells a status. TLA+ `ParentFilter`, `WritesReachReaders`, MCPortsReach*, mutations S64–S67. Not model-
  checked: a delivery that told reaches every child while one that told nothing filters, and the seed's
  filtered re-frame (no model reaches it). Next on top of it: subscriber-list (O20) and reader-stamp (R4).
- **creation-sweeps (O1):** adopt (`create` −61% instructions, 6.5 → 2.2 ms at one CPU, 31.6 → 17.1
  allocations a node). Spec §10.1 gains: while no node writes another, a starting point's check counts a
  node support holds as supported. The `ANY_WRITER` switch is process-wide and permanent once a writer
  exists (lita's graphs will have writers): a finer test needs a model where writers and chains mix.
  TLA+ `TrustStarts`, MC*Trust, MCTrustWriter, mutations L21, L22.
- **lock-free-reads (O19):** adopt, with inline-reads. Values of the 14 primitive types up to 8 bytes live in
  one atomic word; a read takes no lock (`store-split` 5.41 → 3.29 µs, locked instructions −73%; store and
  cell cases 0.75–0.77; 17 of 30 case and CPU pairs faster beyond noise, none slower). Instructions rise
  1–14% from a 32-byte `Ref` copied through calls not inlined; with inline-reads and a 16-byte `Ref`,
  `store-split` is −3.0%. For the maintainer: `Ref`'s API for these types (§3.3: `ptr_eq` compares bits,
  `as_arc` and `into_arc` allocate, `K: 'static`; keep `as_arc` at 32 bytes or drop it at 16); the quiet
  checks of `lithia::test::settled` reordered (waves first, then each node's lock), which a loom model
  found BASE passing only through the cell's lock; two orderings loom 0.7 cannot exercise (the reader's
  first load, the writer's last store). Kept mutations V1–V3.
- **heavy-spread (O8):** sound, nothing moves on two CPUs; judged by the maintainer's 16-core run
  (command in its README).
- **erased-bodies (O22):** measured; for the maintainer. The premise was wrong: bodies were already behind
  `dyn` at `BASE`, and what each `node!` compiled again was the creation entry points, made distinct by the
  default comparator's closure type. Comparators are now function pointers, and each entry point erases
  its body into a core generic over the value type only. The compiler's instructions per invocation fall
  24–44% for forms with a body and 81% for a source node; whole probes cost 1–12% less at 20 copies, 6–20%
  at 40. The first copies of a value type cost more than at `BASE` (`derived`: about 550 M instructions over
  the first 20, against 100 M), so a crate with few nodes per value type gains less. Run time unchanged
  (instructions −0.5% to +0.2%, every timing within noise). The timed compile stage was too noisy here to
  decide any form but `source` (−87%): re-time it on a quiet machine with `--repeats 5` before adoption.
- **To check before adoption:** at `BASE`, an output's value becomes readable before its stamp is taken,
  the order the commit-stamp fix corrected for a node's own value; it may give an output's reader an older
  stamp than the value it read.

## The maintainer's review (2026-12-05, evening)

- **creation-sweeps and drop-wakes:** adopt both now, ahead of the ownership round; whatever that round
  replaces, it replaces later. drop-wakes' 1 ms linger goes in with them.
- **lock-free-reads:** adopt; for the 14 primitive types `Ref` drops `as_arc` and `into_arc` and holds the
  value itself, 16 bytes (spec §3.3 says so).
- **subnode-readers:** adopt only once TLA+ covers its two unchecked rules (a delivery that told reaches
  every child, one that told nothing filters; the seed's filtered re-frame, which no model reaches yet).
- **outside-write-allocs:** adopt; its per-thread leftovers are acceptable.
- **in-place:** adopt; spec §11.4 step 1 and §15 name the in-place copy under the value cell's lock and its
  1 KiB bound.
- **record-size:** adopt with its guard: a test fails if the node record's allocation passes 1 000 bytes, so a
  new word in the record is a deliberate, measured choice.
- **O22:** run in this round, before the combined experiment.
- **Version:** the round's changes join 1.0.0-rc.3, still unreleased on research-and-development, through one
  combined branch checked in full.
- **subnode-readers' two rules are now modelled** (branch commit `553f364`): a delivery that told a status
  reaches every child (MCPortsReachTold, MCPortsReachToldBody; mutations S68, S69) and a seed's re-frame of
  a filtered wave (MCPortsReachReflow; S70); old counts held, no engine change. Still unmodelled: a body's
  write changing only some sub-nodes of a source that tells (the model's body writes change all), a
  generator writing a source that tells, and filtered releases of derived nodes (not built). Ready to adopt.

## The maintainer's review (2026-12-10)

- **erased-bodies (O22):** adopt. Its compile stage is timed again on a quiet machine before the combined
  branch is checked in full.
- **The combines are measured as experiments of their own,** each on top of the adopted experiments it
  builds on, so their increments are known before adoption: `combine-subnode-path` (tell-on-change O12,
  then reader-stamp R4, on subnode-readers O11 and whole-version O13) and `combine-children`
  (subscriber-list O20 on children-reserve O16 and subnode-readers O11).
- **combine-subnode-path:** adopt tell-on-change (O12) and reader-stamp (R4) on subnode-readers and
  whole-version. O12 takes the `told` lock and its test off every sub-node path (about −130 instructions a
  write, −120 a release); R4 passes its pre-registered rule on O11 (`cell-outputs` `stamp_for` −2 048 against
  `cell` +384), though not for the reason the retry gave: O11 leaves it nothing to save on `store-outputs`.
  The whole against `BASE`: `store` −38.1% instructions (0.65 at one and two CPUs), `store-outputs` −42.7%
  (0.66 / 0.51), p99 12.0 → 8.2 and 16.1 → 8.0 µs, 17 → 12 allocations a write; no case slower beyond noise.
  Guard variables worse: `cell` +2.4% instructions (O13's whole-read compare +384, R4's test +384,
  O11 +194), time within noise. Merging O12 into O11 made a plain source's write always filter; the models'
  telling delivery of a source is now wider than the engine's (noted in `docs/tla/README.md`).
- **combine-children:** adopt subscriber-list (O20) on children-reserve and subnode-readers. On P (O16 + O11)
  it saves 1 137 instructions a write in the filtered walk: `store` −4.6%, `cell` and `store-create` −3.4%,
  `store-outputs` −2.3%, `cell-outputs` −2.0%, beyond noise; no case rises; `store-create` 19 allocations
  fewer; time within noise. It meets its own 3% threshold but not its −4% to −8% estimate (15.5
  instructions a skipped entry, not 5–8). The whole against `BASE`: `store` −40.0% (8.8 → 5.6 µs),
  `store-outputs` −43.8% (8.9 → 5.5 µs), p99 at one CPU 21.3 → 7.2 and 11.6 → 6.8 µs. Not measured: the
  list never shrinks (a node that once had 10 000 children keeps about 320 KB until freed), and compaction
  is one O(n) pass. Merged with O11, O16's reserve reaches only `live`, so `store-all` keeps `BASE`'s 27
  allocations a write; entries are 32 bytes, not 24.
- **heavy-spread (O8):** rejected after the 16-core run: `parallel` at 8 CPUs ≈1.10×, within BASE's spread;
  no case moves beyond noise at any count ([heavy-spread](experiments/heavy-spread.md)).
- **combine-subnode-path:** adopt tell-on-change (O12) and reader-stamp (R4), both, on subnode-readers and
  whole-version.
- **combine-children:** adopt subscriber-list (O20) on children-reserve and subnode-readers.
- **Ownership (option B and inline drops):** fold into this round. Once the combined branch is built, B with
  its repair (eager edges and the rise side, `research/ownership/counted-model`) and drops made inline by the
  thread that lets go, with no drop threads, go onto it, replacing creation-sweeps' trust and drop-wakes' pool;
  then the full verification, which the maintainer may run locally, before the merge.
- **record-size (R3):** adopt with its 1 000-byte bound ignored: on the combined branch the record is 1 024
  bytes (subnode-readers' wider subscriber entries, lock-free-reads' value cell). Node size is a round of its
  own, `research/node-size`.

## Adopted (2026-12-10)

`verify/rc3-adoption` merged into `research-and-development` as `4242d12`, after the full verification: CI on
every platform, the extended run (loom at bound 4 with and without the fast path, Miri, stress, the kept
mutations), every TLA+ model at its recorded count (61 of 61) and every TLA+ mutation as expected (102),
the TLA+ runs on the maintainer's machine. It carries every adopted experiment above, ownership's counted
support with its repair and cascade mark, drops made inline, and the fixes found on the way (an output's
stamp order, the output stream's flag, a primitive's lock-free write against a new stream, a dependency
used only through field paths). The new baseline, step 10, is
[baseline-adopted](experiments/baseline-adopted.md); the round then closed with its experiments condensed
(step 11).
