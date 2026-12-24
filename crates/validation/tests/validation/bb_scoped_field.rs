// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BB: an effect owned by a struct field through `.scoped()` (spec §10.2).

use lithia::{DerivedHandle, SourceHandle, State, node};

use crate::common::bump;

struct Widget {
    watch: DerivedHandle<()>,
}

impl Widget {
    fn new(count: &SourceHandle<u32>, runs: &SourceHandle<u32>) -> Widget {
        let (count, runs): (SourceHandle<u32>, SourceHandle<u32>) = (count.clone(), runs.clone());
        Widget {
            watch: node!(|count| {
                let _ = count.get();
                runs.update(bump);
            })
            .scoped(),
        }
    }
}

#[lithia::test]
async fn case_bb_a_scoped_field() {
    let count: SourceHandle<u32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let widget: Widget = Widget::new(&count, &runs);
    lithia::flush().await;
    count.set(1);
    lithia::flush().await;
    assert_eq!(*runs.get(), 2);
    drop(widget); // stops the effect
    count.set(2);
    lithia::flush().await;
    assert_eq!((*runs.get(), lithia::testing::live_nodes().await), (2, base));
    let widget: Widget = Widget::new(&count, &runs);
    lithia::flush().await;
    let kept: DerivedHandle<()> = widget.watch.clone();
    drop(widget);
    count.set(3);
    lithia::flush().await;
    assert_eq!(*runs.get(), 4); // the clone keeps it running
    assert!(kept.node.state().get() == State::Ready, "no ghost");
    drop(kept);
    assert_eq!(lithia::testing::live_nodes().await, base);
}
