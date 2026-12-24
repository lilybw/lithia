// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AP: captures through a `Vec`, `self` and a generic helper are internal handles (spec §4.2).

use lithia::{SourceHandle, node};

#[derive(Clone)]
struct Panel {
    count: SourceHandle<u32>,
    total: SourceHandle<u32>,
}

impl Panel {
    fn watch(&self) {
        let count: SourceHandle<u32> = self.count.clone();
        node!(|count| self.total.set(*count.get()));
    }
}

fn watch_generic<R: lithia::Readable<Value = u32> + Clone + Send + Sync + 'static>(n: &R, seen: &SourceHandle<u32>) {
    let n: R = n.clone();
    let seen: SourceHandle<u32> = seen.clone();
    node!(|n| seen.set(*n.get()));
}

#[lithia::test]
async fn case_ap_captures_are_internal_handles() {
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    {
        let items: Vec<SourceHandle<u32>> = vec![node!(1), node!(2)];
        let a: SourceHandle<u32> = node!(0);
        node!(|a| seen.set(*a.get() + items.iter().map(|item: &SourceHandle<u32>| *item.get()).sum::<u32>()));
        lithia::flush().await;
        assert_eq!((*seen.get(), lithia::testing::live_nodes().await), (3, base + 4));
    }
    assert_eq!(lithia::testing::live_nodes().await, base);
    {
        let panel: Panel = Panel { count: node!(7), total: node!(0) };
        panel.watch();
        lithia::flush().await;
        assert_eq!((*panel.total.get(), lithia::testing::live_nodes().await), (7, base + 3));
    }
    assert_eq!(lithia::testing::live_nodes().await, base);
    {
        let n: SourceHandle<u32> = node!(9);
        watch_generic(&n, &seen);
        watch_generic(&n.accessor(), &seen);
        lithia::flush().await;
        assert_eq!((*seen.get(), lithia::testing::live_nodes().await), (9, base + 3));
    }
    assert_eq!(lithia::testing::live_nodes().await, base);
}
