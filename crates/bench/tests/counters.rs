// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The runner's `--counters` against the trace event lithia emits as a node rises from zero (spec §10.1, §12).

use lithia_bench::measure::counters::{self, Counts};
use lithia_bench::workloads::{self, lifetimes, lithia_task};

/// Temporary anchors taken on a supported node.
const RISES: u64 = 10;

#[test]
fn every_figure_comes_from_an_event_lithia_emits() {
    counters::install();
    workloads::runtime(2).block_on(lithia_task(async {
        let _ = lifetimes::last_handle_drops(1, RISES).await;
    }));
    let counts: Counts = counters::take();
    assert!(counts.rises >= RISES && counts.rise_walked >= RISES && counts.rise_most > 0, "{}", counts.line("all"));
}
