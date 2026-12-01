// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Times writes a reader keeps its value against, over 100, 1 000 and 10 000 nodes below it, to see
//! how a write's cost grows with the region `equals` cuts off; run on request, in release:
//! `cargo test -p lithia-test --release --test cut_short -- --ignored --nocapture`.

use std::time::{Duration, Instant};

use lithia::{DerivedNode, SourceNode, node};

/// Nodes in the chain below the reader.
const SIZES: [u64; 3] = [100, 1_000, 10_000];
/// Rounds timed per size; the median is reported.
const ROUNDS: usize = 7;
/// Least time one round of writes takes.
const ROUND: Duration = Duration::from_millis(100);

#[lithia::test]
#[ignore = "a timing: run on request, in release"]
async fn a_write_cut_short_by_equals_costs_the_same_over_any_region() {
    for size in SIZES {
        let source: SourceNode<u64> = node!(0);
        // No written value reaches the threshold, so the reader keeps 0 and nothing below it runs.
        let reader: DerivedNode<u64> = node!(|source| u64::from(*source.get() > u64::MAX / 2));
        let mut tail: DerivedNode<u64> = reader.clone();
        for _ in 0..size {
            let previous: DerivedNode<u64> = tail.clone();
            tail = node!(|previous| *previous.get() + 1);
        }
        lithia::flush().await;
        let mut value: u64 = 0;
        // Writes per round: doubled until a batch takes a quarter of a round, then scaled to one.
        let mut writes: u32 = 1;
        loop {
            let start: Instant = Instant::now();
            for _ in 0..writes {
                value += 1;
                source.set(value);
                lithia::flush().await;
            }
            if start.elapsed() >= ROUND / 4 {
                writes *= 4;
                break;
            }
            writes *= 2;
        }
        let mut rounds: Vec<f64> = Vec::with_capacity(ROUNDS);
        for _ in 0..ROUNDS {
            let start: Instant = Instant::now();
            for _ in 0..writes {
                value += 1;
                source.set(value);
                lithia::flush().await;
            }
            rounds.push(start.elapsed().as_secs_f64() * 1e9 / f64::from(writes));
        }
        assert_eq!(*tail.get(), size, "the reader kept its value");
        let mut sorted: Vec<f64> = rounds.clone();
        sorted.sort_by(f64::total_cmp);
        let listed: Vec<String> = rounds.iter().map(|ns: &f64| format!("{ns:.0}")).collect();
        println!(
            "{{\"size\": {size}, \"writes_per_round\": {writes}, \"ns_per_write_median\": {:.0}, \"rounds_ns\": [{}]}}",
            sorted[ROUNDS / 2],
            listed.join(", ")
        );
    }
}
