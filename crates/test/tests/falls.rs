// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The `lithia: falls` trace event: what an operation reports of the support counts that fell, the candidates
//! they made and the rises it walked (spec §10.1). In a binary of its own, so no other test's operations count.

use lithia::{DerivedHandle, SourceHandle, node};
use lithia_test::{Captured, events};
use std::sync::{Arc, Mutex};

use tracing::Level;

/// One event's fields.
#[derive(Debug, Default, Clone, Copy)]
struct Report {
    falls: u64,
    candidates: u64,
    rises: u64,
    rise_walked: u64,
    rise_most: u64,
}

fn field(event: &Captured, name: &str) -> u64 {
    let prefix: String = format!("{name}=");
    let value: &str = event.text.split(' ').find_map(|part: &str| part.strip_prefix(prefix.as_str())).expect("a field");
    value.parse().expect("a number")
}

/// The reports made since the first `from` events, one per operation that had something to report.
fn reports(from: usize) -> Vec<Report> {
    events().lock().unwrap()[from..]
        .iter()
        .filter(|event: &&Captured| event.level == Level::TRACE && event.text.contains("lithia: falls"))
        .map(|event: &Captured| Report {
            falls: field(event, "falls"),
            candidates: field(event, "candidates"),
            rises: field(event, "rises"),
            rise_walked: field(event, "rise_walked"),
            rise_most: field(event, "rise_most"),
        })
        .collect()
}

fn mark() -> usize {
    events().lock().unwrap().len()
}

fn sum(reports: &[Report], of: impl Fn(&Report) -> u64) -> u64 {
    reports.iter().map(of).sum()
}

/// What trial deletions reported since the first `from` events: (candidates, walked, released, stopped).
fn trials(from: usize) -> Vec<(u64, u64, u64, bool)> {
    events().lock().unwrap()[from..]
        .iter()
        .filter(|event: &&Captured| event.level == Level::TRACE && event.text.contains("lithia: trial"))
        .map(|event: &Captured| {
            (
                field(event, "candidates"),
                field(event, "walked"),
                field(event, "released"),
                event.text.contains("stopped=true"),
            )
        })
        .collect()
}

/// The rises, the nodes they walked and the most one walked.
fn rises(reports: &[Report]) -> (u64, u64, u64) {
    let most: u64 = reports.iter().map(|r: &Report| r.rise_most).max().unwrap_or(0);
    (sum(reports, |r: &Report| r.rises), sum(reports, |r: &Report| r.rise_walked), most)
}

#[lithia::test]
async fn an_operation_reports_the_falls_the_candidates_and_the_rises_it_had() {
    let _ = events();

    // Nothing fell and nothing rose: no report.
    let from: usize = mark();
    let plain: SourceHandle<u32> = node!(1);
    plain.set(2);
    lithia::flush().await;
    let _ = lithia::testing::live_nodes().await;
    assert!(reports(from).is_empty(), "{:?}", reports(from));
    drop(plain);

    // A hub's last anchor goes: its support falls, and each watcher's with it.
    const WATCHERS: u64 = 5;
    let hub: SourceHandle<u32> = node!(0);
    for _ in 0..WATCHERS {
        node!(|hub| {
            let _ = hub.get();
        });
    }
    lithia::flush().await;
    let from: usize = mark();
    drop(hub);
    let _ = lithia::testing::live_nodes().await;
    let fell: Vec<Report> = reports(from);
    assert!(sum(&fell, |r: &Report| r.falls) > WATCHERS, "{fell:?}");
    assert!(fell.iter().all(|r: &Report| r.falls > 0 || r.rises > 0), "an empty report: {fell:?}");
    assert_eq!(sum(&fell, |r: &Report| r.rises), 0, "{fell:?}");

    // A cycle only its own members support: the fall of its source makes candidates, which trials settle.
    let x: SourceHandle<u32> = node!(0);
    let d: DerivedHandle<u32> = node!(|x| *x.get() + 1);
    let w: DerivedHandle<()> = node!(|d| {
        if *d.get() > 5 {
            x.set(0);
        }
    });
    lithia::flush().await;
    drop((d, w));
    let _ = lithia::testing::live_nodes().await;
    let from: usize = mark();
    drop(x);
    let _ = lithia::testing::live_nodes().await;
    let cycle: Vec<Report> = reports(from);
    assert!(sum(&cycle, |r: &Report| r.candidates) > 0, "{cycle:?}");
    assert_eq!(trials(from), vec![(1, 3, 3, false)], "one trial claims the cycle and lets all of it go");

    // A cycle one of whose nodes still has a handle: the trial claims it and keeps all of it.
    let x: SourceHandle<u32> = node!(0);
    let d: DerivedHandle<u32> = node!(|x| *x.get() + 1);
    let w: DerivedHandle<()> = node!(|d| {
        if *d.get() > 5 {
            x.set(0);
        }
    });
    lithia::flush().await;
    drop(w);
    let _ = lithia::testing::live_nodes().await;
    let from: usize = mark();
    drop(x);
    let _ = lithia::testing::live_nodes().await;
    assert_eq!(trials(from), vec![(1, 2, 0, false)], "an anchored node keeps what it reaches");
    drop(d);
    let _ = lithia::testing::live_nodes().await;

    // A temporary anchor on a supported node rises from zero, and its walk visits what is below.
    let s: SourceHandle<u32> = node!(0);
    let trigger: SourceHandle<u32> = node!(0);
    let hub: DerivedHandle<u32> = node!(|s| *s.get());
    for _ in 0..20 {
        node!(|hub| {
            let _ = hub.get();
        });
    }
    fn helper(n: &lithia::Accessor<u32>) -> u32 {
        *n.get()
    }
    node!(|trigger| {
        let _ = trigger.get();
        helper(&hub.accessor())
    });
    drop(hub);
    lithia::flush().await;
    let from: usize = mark();
    for value in 1..=3u32 {
        trigger.set(value);
        lithia::flush().await;
    }
    let rose: Vec<Report> = reports(from);
    assert!(sum(&rose, |r: &Report| r.rises) >= 3, "{rose:?}");
    assert!(sum(&rose, |r: &Report| r.rise_walked) >= 3, "{rose:?}");
    assert!(
        rose.iter().all(|r: &Report| r.rise_most <= r.rise_walked && (r.rises == 0 || r.rise_most > 0)),
        "{rose:?}"
    );
    drop(s);
    // An anchor that returns to a node support let go of makes it live again, and its walk visits what is below.
    let go: SourceHandle<u32> = node!(0);
    let slot: Arc<Mutex<Option<lithia::Accessor<u32>>>> = Arc::new(Mutex::new(None));
    let p: SourceHandle<u32> = node!(1);
    let d: DerivedHandle<u32> = node!(|p| *p.get());
    let r0: DerivedHandle<u32> = node!(|d| *d.get());
    let r1: DerivedHandle<u32> = node!(|d| *d.get());
    let w: DerivedHandle<()> = node!(|go| {
        if *go.get() > 0 {
            *slot.lock().unwrap() = Some(d.accessor());
        }
        let _ = (r0.get(), r1.get());
    })
    .scoped();
    lithia::flush().await;
    drop((r0, r1, d, p));
    let _ = lithia::testing::live_nodes().await;
    let from: usize = mark();
    go.set(1);
    lithia::flush().await;
    let _ = lithia::testing::live_nodes().await;
    let back: Vec<Report> = reports(from);
    // Two passes over the node and the two nodes it brought back, the second finding nothing to cross.
    assert_eq!(rises(&back), (1, 6, 6), "{back:?}");
    drop((w, go));
    slot.lock().unwrap().take();

    // The same where what is below was live already, through another parent: the walk goes no further.
    let go: SourceHandle<u32> = node!(0);
    let slot: Arc<Mutex<Option<lithia::Accessor<u32>>>> = Arc::new(Mutex::new(None));
    let p: SourceHandle<u32> = node!(1);
    let other: SourceHandle<u32> = node!(2);
    let d: DerivedHandle<u32> = node!(|p| *p.get());
    let join: DerivedHandle<u32> = node!(|d, other| *d.get() + *other.get());
    let w: DerivedHandle<()> = node!(|go| {
        if *go.get() > 0 {
            *slot.lock().unwrap() = Some(d.accessor());
        }
        let _ = join.get();
    })
    .scoped();
    lithia::flush().await;
    drop((join, d, p));
    let _ = lithia::testing::live_nodes().await;
    let from: usize = mark();
    go.set(1);
    lithia::flush().await;
    let _ = lithia::testing::live_nodes().await;
    let back: Vec<Report> = reports(from);
    assert_eq!(rises(&back), (1, 1, 1), "{back:?}");
    drop((w, go, other));
    slot.lock().unwrap().take();
}
