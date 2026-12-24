<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

| Benchmark | Result | Informs |
|---|---|---|
| Spawn overhead | 550 ns per run spawned vs 1 ns per body inline | Whether the fast path (11.4 step 4) belongs in v0 |
| Framing | fan-out of 1000: 464.48 µs per write; 100 writes: 15.02 µs batched in a lithia task vs 117.97 µs one batch per write | Whether framing needs caching, and batching advice (6.2) |
| Fan-in contention | 12800 writes into a 64-parent join: 2.24 µs per write, join ran 4411 times | The lock design (11.4 step 1) |
| Clock contention | 1 writer(s): 437 ns per write; 2 writer(s): 311 ns per write; 4 writer(s): 249 ns per write | Falling back to one seen version per parent (5, 7.2) |
| Protocol overhead | 590 ns per node run vs 1 ns per node under a global lock (MV-RP measured 20–25% for its full machinery) | Whether lithia's subset of MV-RP is as cheap as expected (11.4) |
| Writer sets in meshes | n=2: 3 runs (n²=4); n=3: 5 runs (n²=9); n=4: 7 runs (n²=16); n=6: 12 runs (n²=36); n=8: 20 runs (n²=64) | Whether accumulation needs tuning (7.4) |
| Drop churn | 100 per-item effects recreated: 228.44 µs per rerun | Batching drops (10.2, 10.3) |
| Rerun rates | one node driven as fast as flush allows: 826013 runs/s (warning threshold default 50 000/s) | The default threshold for the rerun-rate warning (12, 17) |
| Handles | clone and drop 24 ns with the anchoring count vs 11 ns for a bare `Arc`; a read 9 ns | Whether the per-node token design is needed (10.1) |
| Creation and letting go | creating a bound effect 1.16 µs, one held by support 929 ns; dropping the hub's handle lets go of 10000 watchers and frees them in 5.81 ms, against 5.51 ms to free as many scoped watchers by their handles | The cost of support at creation and of letting go of a hub's downstream (10.1) |
| Rebuilding children | 100 children rebuilt: 214.34 µs per rerun | Generations against value-held children (drop churn above; 6.2) |
| Last-handle drops | 128 ns per drop on one thread, 128 ns on each of two | The cost of a last-handle drop on a supported node, which takes no lock (10.1) |
| Keyed rows | 100 rows, per list rerun: unchanged: 444 ns rebuilt, 715 ns keyed; one changed: 222.25 µs rebuilt, 42.15 µs keyed; reversed: 221.26 µs rebuilt, 42.60 µs keyed; all changed: 218.22 µs rebuilt, 199.62 µs keyed | What reclaiming children by key saves over rebuilding them (10.1, Keyed nodes) |
| Discarded values | a run whose value `equals` keeps: 1.17 µs per write and flush; an equal write: 44 ns; a `String` write: 146 ns | Which drops run where they are let go rather than gathered (10.3) |
| Wide creation | one run creating 10000 children: 21.08 ms per rerun, 2.11 µs per child | Creation bookkeeping per run (10.1) |
