// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The runner's `--counters` against the trace events lithia emits as it lets go (spec §10.1, §12).

use lithia::{DerivedHandle, SourceHandle, node};
use lithia_bench::measure::counters::{self, Counts};
use lithia_bench::workloads::{self, lifetimes, lithia_task};

/// Effects on the hub; few, so a candidate's share of the falls prints above zero.
const WATCHERS: u64 = 20;
/// Temporary anchors taken on a supported node.
const RISES: u64 = 10;

/// Lets go of a hub's effects, of a loop through a trial, and anchors a supported node from zero.
async fn let_go_of_everything() {
    let hub: SourceHandle<u64> = workloads::source(0);
    lifetimes::supported(&hub, None, WATCHERS);
    lithia::flush().await;
    drop(hub); // its fall lets go of every effect, which writes nothing: no trial
    let x: SourceHandle<u64> = node!(0);
    let d: DerivedHandle<u64> = node!(|x| *x.get() + 1);
    let w: DerivedHandle<()> = node!(|d| {
        if *d.get() > 5 {
            x.set(0);
        }
    });
    lithia::flush().await;
    drop((d, w));
    drop(x); // `x`, `d` and `w` count only each other now: a trial lets go of them
    let _ = lifetimes::last_handle_drops(1, RISES).await;
}

#[test]
fn every_figure_comes_from_an_event_lithia_emits() {
    counters::install();
    workloads::runtime(2).block_on(lithia_task(let_go_of_everything()));
    let counts: Counts = counters::take();
    assert!(counts.falls > WATCHERS, "falls {}", counts.falls);
    assert!(counts.candidates > 0 && counts.trials > 0, "candidates {}, trials {}", counts.candidates, counts.trials);
    assert!(counts.trial_released >= 3, "a trial let go of {}", counts.trial_released);
    assert!(counts.rises >= RISES && counts.rise_walked >= RISES, "rises {}", counts.rises);
    // Only a trial that meets an older one is stopped by it, which this workload never makes.
    let line: String = counts.line("all").replace(", 0 stopped by another", "");
    let zero: Option<&str> = line
        .split([' ', ',', ';', '(', ')'])
        .find(|figure: &&str| figure.trim_end_matches('%').parse::<f64>().is_ok_and(|value: f64| value == 0.0));
    assert!(zero.is_none(), "a figure no event of lithia's moves: {line}");
}
