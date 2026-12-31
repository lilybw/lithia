// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Bodies that write what they read: where a loop is cut.

use std::time::Duration;

use lithia::{Accessor, DerivedHandle, SourceHandle, node};

/// Case A: nested creation and a write-back stop (spec §6.2, §7.4).
// Must compile, add exactly one element, run the expansion once and leave callcount at 1.
#[lithia::test]
async fn case_a_nested_creation() {
    let array: SourceHandle<Vec<Accessor<i32>>> = node!(Vec::new());
    let callcount: SourceHandle<i32> = node!(0);

    let _expansion: DerivedHandle<()> = node!(|array| {
        callcount.update(|n: &i32| n + 1);
        let c: SourceHandle<i32> = node!(42);
        println!("expansion memo run {}", callcount.get()); // prints 1: bodies see their own writes
        array.update(|old: &Vec<Accessor<i32>>| {
            // applied; `_expansion` itself is cut (spec §7.4)
            let mut v: Vec<Accessor<i32>> = old.clone();
            v.push(c.accessor());
            v
        });
    });

    array.set(Vec::new());
    lithia::flush().await;

    assert_eq!(*callcount.get(), 1);
    assert_eq!(array.get().len(), 1);
}

/// Case C: clamping cycle: the write-back stops at the node it writes (spec §7.4).
#[lithia::test]
async fn case_c_clamp_cycle() {
    let x: SourceHandle<i32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    let _clamp: DerivedHandle<()> = node!(|x| {
        runs.update(|n: &u32| n + 1);
        if *x.get() > 10 {
            x.set(10);
        }
    });
    x.set(15);
    lithia::flush().await;
    assert_eq!((*x.get(), *runs.get()), (10, 1)); // the write-back stops at x
}

/// Case H: sibling of a write cycle: it ends on the clamped value (spec §7.4, §8).
#[lithia::test]
async fn case_h_cycle_sibling() {
    let x: SourceHandle<i32> = node!(0);
    let _clamp: DerivedHandle<()> = node!(|x| if *x.get() > 10 {
        x.set(10);
    });
    let shown: DerivedHandle<i32> = node!(|x| *x.get());
    x.set(15);
    lithia::flush().await;
    assert_eq!(*shown.get(), 10); // the sibling's final value is the clamped one; it may briefly see 15 first
}

/// Case M: clamping through a memo: the pure node reruns, only the writer is cut (spec §7.4).
#[lithia::test]
async fn case_m_clamp_through_memo() {
    let x: SourceHandle<i32> = node!(0);
    let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
    let _clamp: DerivedHandle<()> = node!(|doubled| if *doubled.get() > 20 {
        x.set(10);
    });
    x.set(15);
    lithia::flush().await;
    assert_eq!((*x.get(), *doubled.get()), (10, 20)); // the pure node reruns; only the writer is cut
}

/// Case P: unconditional write-back through a memo stops (spec §7.2, §7.4).
#[lithia::test]
async fn case_p_unconditional_writeback() {
    let x: SourceHandle<i32> = node!(0);
    let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
    let _back: DerivedHandle<()> = node!(|doubled| x.set(*doubled.get() / 2 + 1));
    x.set(5);
    lithia::flush().await; // returns: the writer check applies at every step
    assert_eq!((*x.get(), *doubled.get()), (6, 12));
}

/// Case Q: a cut scoped to its item (spec §7.4).
#[lithia::test]
async fn case_q_cut_scoped_to_its_item() {
    let feed = node!((tick) async {
        for i in 1..=2u32 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            emit { tick: i };
        }
    });
    let tick: SourceHandle<u32> = feed.tick.clone();
    let prefs: SourceHandle<u32> = node!(0);
    let audit: SourceHandle<u32> = node!(0);
    let login: DerivedHandle<u32> = node!(|tick, prefs| {
        if *tick.get() == 1 {
            audit.set(1);
        } // writes on item 1 only
        *prefs.get()
    });
    let _sync: DerivedHandle<()> = node!(|login, tick| if *tick.get() == 2 {
        prefs.set(42);
    });
    lithia::testing::settled(&feed).await;
    assert_eq!(*login.get(), 42); // item 2's propagation window inherits tick's empty writer set, not item 1's
}

/// Case S: a loop through node creation is cut (spec §7.4).
#[lithia::test]
async fn case_s_loop_through_creation() {
    let n: SourceHandle<u32> = node!(0);
    let _holder: DerivedHandle<Option<DerivedHandle<()>>> = node!(|n| { Some(node!(|n| n.update(|v: &u32| v + 1))) });
    lithia::flush().await; // returns: the child the rerun makes writes under the first child's lineage
    assert_eq!(*n.get(), 1);
}

/// Case T: a refused writer releases its children, and reruns once its propagation window settles (spec §7.2, §7.4).
#[lithia::test]
async fn case_t_cut_writer_releases_children() {
    let x: SourceHandle<i32> = node!(0);
    let y: SourceHandle<i32> = node!(0);
    let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
    let clamp: DerivedHandle<bool> = node!(|doubled| {
        let over: bool = *doubled.get() > 20;
        if over {
            x.set(10);
        }
        over
    });
    let shown: DerivedHandle<i32> = node!(|clamp, y| *y.get());
    x.set(15);
    lithia::flush().await; // returns only because the refused `clamp` settles unchanged
    assert!(!*clamp.get()); // then it reran once the propagation window settled, on doubled = 20 (spec §7.4)
    y.set(1);
    lithia::flush().await;
    assert_eq!(*shown.get(), 1); // and `shown` still follows `y`
}

/// Case U: a loader feeds its creator (spec §7.4), through a source that is `.scoped()`, so that the two don't hold each
/// other (spec §10.1).
#[lithia::test]
async fn case_u_loader_feeds_its_creator() {
    let base: usize = lithia::testing::live_nodes().await;
    let id: SourceHandle<u32> = node!(1);
    let cache: SourceHandle<Option<String>> = node!(None, { equals: lithia::eq }).scoped();
    let view: DerivedHandle<(String, Option<DerivedHandle<()>>)> = node!(|id, cache| {
        let current: Option<String> = (*cache.get()).clone();
        let loader: Option<DerivedHandle<()>> = match current.as_ref() {
            Some(_) => None,
            None => Some(node!(async |id| {
                tokio::time::sleep(Duration::from_millis(10)).await;
                cache.set(Some(format!("user-{}", id.get())));
            })),
        };
        (current.unwrap_or_else(|| "loading".to_string()), loader)
    });
    lithia::testing::settled(&view).await;
    assert_eq!(view.get().0, "user-1"); // the loader's write reruns `view`: a creator is not in its child's writer set
    drop((id, cache, view));
    assert_eq!(lithia::testing::live_nodes().await, base); // `cache` went with its last handle
}

/// Case BU: a cut writer reruns once its propagation window has settled, leaving alone what it wrote (spec §7.4).
#[lithia::test]
async fn case_bu_a_cut_writer_reruns() {
    let x: SourceHandle<i32> = node!(0);
    let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
    let over: DerivedHandle<bool> = node!(|doubled| {
        let over: bool = *doubled.get() > 20;
        if over {
            x.set(10);
        }
        over
    });
    x.set(15);
    lithia::flush().await;
    // Cut on its own write, it reran on the settled 20, and is no longer over.
    assert_eq!((*x.get(), *doubled.get(), *over.get()), (10, 20, false));
}
