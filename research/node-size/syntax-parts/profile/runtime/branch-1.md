<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

| Benchmark | Result | Informs |
|---|---|---|
| Spawn overhead | 515 ns per run spawned vs 1 ns per body inline | Whether the fast path (11.4 step 4) belongs in v0 |
| Framing | fan-out of 1000: 434.68 µs per write; 100 writes: 14.18 µs batched in a lithia task vs 98.86 µs one batch per write | Whether framing needs caching, and batching advice (6.2) |
| Fan-in contention | 12800 writes into a 64-parent join: 2.21 µs per write, join ran 2709 times | The lock design (11.4 step 1) |
| Clock contention | 1 writer(s): 401 ns per write; 2 writer(s): 230 ns per write; 4 writer(s): 227 ns per write | Falling back to one seen version per parent (5, 7.2) |
| Protocol overhead | 564 ns per node run vs 1 ns per node under a global lock (MV-RP measured 20–25% for its full machinery) | Whether lithia's subset of MV-RP is as cheap as expected (11.4) |
| Writer sets in meshes | n=2: 3 runs (n²=4); n=3: 5 runs (n²=9); n=4: 7 runs (n²=16); n=6: 20 runs (n²=36); n=8: 24 runs (n²=64) | Whether accumulation needs tuning (7.4) |
| Drop churn | 100 per-item effects recreated: 221.52 µs per rerun | Batching drops (10.2, 10.3) |
| Rerun rates | one node driven as fast as flush allows: 832194 runs/s (warning threshold default 50 000/s) | The default threshold for the rerun-rate warning (12, 17) |
| Handles | clone and drop 22 ns with the anchoring count vs 11 ns for a bare `Arc`; a read 9 ns | Whether the per-node token design is needed (10.1) |
| Creation and letting go | creating a bound effect 891 ns, one held by support 906 ns; dropping the hub's handle lets go of 10000 watchers and frees them in 5.69 ms, against 5.49 ms to free as many scoped watchers by their handles | The cost of support at creation and of letting go of a hub's downstream (10.1) |
| Rebuilding children | 100 children rebuilt: 205.90 µs per rerun | Generations against value-held children (drop churn above; 6.2) |
| Last-handle drops | 130 ns per drop on one thread, 130 ns on each of two | The cost of a last-handle drop on a supported node, which takes no lock (10.1) |
| Keyed rows | 100 rows, per list rerun: unchanged: 501 ns rebuilt, 400 ns keyed; one changed: 218.13 µs rebuilt, 40.75 µs keyed; reversed: 222.57 µs rebuilt, 40.24 µs keyed; all changed: 212.54 µs rebuilt, 193.67 µs keyed | What reclaiming children by key saves over rebuilding them (10.1, Keyed nodes) |
| Discarded values | a run whose value `equals` keeps: 1.13 µs per write and flush; an equal write: 40 ns; a `String` write: 141 ns | Which drops run where they are let go rather than gathered (10.3) |
| Wide creation | one run creating 10000 children: 18.81 ms per rerun, 1.88 µs per child | Creation bookkeeping per run (10.1) |
