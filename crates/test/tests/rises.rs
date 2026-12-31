// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The `lithia: rises` trace event: what an operation reports of the rises from zero it had and the nodes they walked
//! (spec §10.1). In a binary of its own, so no other test's operations count.

use lithia::{DerivedHandle, SourceHandle, node};
use lithia_test::{Captured, events};
use std::sync::{Arc, Mutex};

use tracing::Level;

fn field(event: &Captured, name: &str) -> u64 {
    let prefix: String = format!("{name}=");
    let value: &str = event.text.split(' ').find_map(|part: &str| part.strip_prefix(prefix.as_str())).expect("a field");
    value.parse().expect("a number")
}

/// The rises reported since the first `from` events, the nodes they walked and the most one walked.
fn rises(from: usize) -> (u64, u64, u64) {
    events().lock().unwrap()[from..]
        .iter()
        .filter(|event: &&Captured| event.level == Level::TRACE && event.text.contains("lithia: rises"))
        .fold((0, 0, 0), |(rises, walked, most): (u64, u64, u64), event: &Captured| {
            (rises + field(event, "rises"), walked + field(event, "walked"), most.max(field(event, "most")))
        })
}

fn mark() -> usize {
    events().lock().unwrap().len()
}

#[lithia::test]
async fn an_operation_reports_the_rises_it_had() {
    let _ = events();

    // A handle that goes, with all it held, is no rise.
    let hub: SourceHandle<u32> = node!(0);
    node!(|hub| {
        let _ = hub.get();
    });
    lithia::flush().await;
    let from: usize = mark();
    drop(hub);
    let _ = lithia::testing::live_nodes().await;
    assert_eq!(rises(from), (0, 0, 0));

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
    let (rose, walked, most): (u64, u64, u64) = rises(from);
    assert!(
        rose >= 3 && walked >= rose && (1..=walked).contains(&most),
        "{rose} rises walked {walked}, at most {most}"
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
    // Two passes over the node and the two nodes it brought back, the second finding nothing to cross.
    assert_eq!(rises(from), (1, 6, 6));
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
    assert_eq!(rises(from), (1, 1, 1));
    drop((w, go, other));
    slot.lock().unwrap().take();
}
